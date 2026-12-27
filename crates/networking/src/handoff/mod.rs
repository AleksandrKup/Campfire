//! Explicit, bounded, one-use device handoff over the existing shared QUIC endpoint.
//! The network task never reads local profile files or knows their paths.
mod ticket;

use crate::{session::ContactsConnection, shared_endpoint::Binding};
use campfire_application::profile::handoff::{Failure, Invitation};
use campfire_infrastructure::profile_backup::MAX_PROFILE_PLAINTEXT_BYTES;
use iroh::{
    PublicKey, SecretKey,
    endpoint::{Accepting, Connection, RecvStream, SendStream},
};
use std::{sync::mpsc as mailbox, time::Duration};
use ticket::{Proof, Ticket};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
    task::JoinHandle,
    time::timeout,
};
use zeroize::Zeroizing;

pub(crate) const ALPN: &[u8] = b"campfire/device-handoff/1";
const AUTH_LIMIT: Duration = Duration::from_secs(8);
const CONNECT_LIMIT: Duration = Duration::from_secs(20);
const TRANSFER_LIMIT: Duration = Duration::from_secs(90);
const CONFIRM_LIMIT: Duration = Duration::from_secs(90);
const RECEIVE: u8 = 1;
const STAGED: u8 = 2;
const RELEASED: u8 = 3;
const COMMITTED: u8 = 4;
pub type Payload = Zeroizing<Vec<u8>>;

pub enum Command {
    Confirm,
    Profile(Payload),
    Staged,
    Released,
    Committed,
}

pub enum Event {
    Compare {
        device: PublicKey,
        account: PublicKey,
        code: String,
    },
    Prepare,
    Stage(Payload),
    Release,
    Commit,
    Complete,
    Failed(Failure),
}

pub struct Transfer {
    commands: mpsc::Sender<Command>,
    events: mailbox::Receiver<Event>,
    task: JoinHandle<()>,
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Transfer {
    pub fn send(&self, command: Command) -> Result<(), Failure> {
        self.commands
            .try_send(command)
            .map_err(|_| Failure::Interrupted)
    }

    pub fn poll(&self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mailbox::TryRecvError::Empty) => None,
            Err(mailbox::TryRecvError::Disconnected) => Some(Event::Failed(Failure::Interrupted)),
        }
    }

    fn start(
        binding: Binding,
        device: SecretKey,
        ticket: Ticket,
        incoming: Option<mpsc::Receiver<Accepting>>,
    ) -> Self {
        let (commands, requests) = mpsc::channel(2);
        let (publish, events) = mailbox::sync_channel(6);
        let mut channel = Channel { requests, publish };
        let runtime = binding.runtime.clone();
        let task = runtime.spawn(async move {
            let result = channel.run(binding, device, ticket, incoming).await;
            let _ = channel.publish.try_send(match result {
                Ok(()) => Event::Complete,
                Err(reason) => Event::Failed(reason),
            });
        });
        Self {
            commands,
            events,
            task,
        }
    }
}

impl ContactsConnection {
    pub fn handoff_binding_in_progress(&self) -> bool {
        self.shared()
            .is_some_and(|endpoint| endpoint.binding_in_progress())
    }

    pub fn offer_handoff(&self, device: SecretKey) -> Result<(Invitation, Transfer), Failure> {
        let endpoint = self.shared().ok_or(Failure::NotReady)?;
        let binding = endpoint.handoff_binding().ok_or(Failure::NotReady)?;
        let ticket = Ticket::issue(&binding, device.public())?;
        let invitation = ticket.encode()?;
        let incoming = endpoint.accept_handoff().ok_or(Failure::Busy)?;
        Ok((
            invitation,
            Transfer::start(binding, device, ticket, Some(incoming)),
        ))
    }

    pub fn receive_handoff(
        &self,
        device: SecretKey,
        invitation: Invitation,
    ) -> Result<Transfer, Failure> {
        let binding = self
            .shared()
            .and_then(|endpoint| endpoint.handoff_binding())
            .ok_or(Failure::NotReady)?;
        let ticket = Ticket::parse(&invitation, &binding, device.public())?;
        Ok(Transfer::start(binding, device, ticket, None))
    }
}

struct Channel {
    requests: mpsc::Receiver<Command>,
    publish: mailbox::SyncSender<Event>,
}
struct Link {
    connection: Connection,
    output: SendStream,
    input: RecvStream,
    remote_device: PublicKey,
    proof: Proof,
}

impl Channel {
    fn emit(&self, event: Event) -> Result<(), Failure> {
        self.publish.try_send(event).map_err(|_| Failure::Cancelled)
    }

    async fn run(
        &mut self,
        binding: Binding,
        device: SecretKey,
        ticket: Ticket,
        incoming: Option<mpsc::Receiver<Accepting>>,
    ) -> Result<(), Failure> {
        let sender = incoming.is_some();
        let mut link = if let Some(mut offers) = incoming {
            timeout(Duration::from_secs(ticket::LIFETIME_SECS), async {
                while let Some(accepting) = offers.recv().await {
                    if let Ok(Ok(link)) =
                        timeout(AUTH_LIMIT, accept(accepting, &ticket, &device)).await
                    {
                        return Ok(link);
                    }
                }
                Err(Failure::Interrupted)
            })
            .await
            .map_err(|_| Failure::Expired)??
        } else {
            timeout(CONNECT_LIMIT, connect(&binding, &ticket, &device))
                .await
                .map_err(|_| Failure::Unreachable)??
        };
        // No more connections can claim this offer. The code only applies
        // to the authenticated channel held below.
        drop(ticket);
        drop(device);
        self.emit(Event::Compare {
            code: link.proof.code(),
            device: link.remote_device,
            account: if sender {
                binding.endpoint.id()
            } else {
                link.connection.remote_id()
            },
        })?;
        let connection = link.connection.clone();
        let confirmation = async {
            if !matches!(self.requests.recv().await, Some(Command::Confirm)) {
                return Err(Failure::Cancelled);
            }
            if sender {
                link.expect(RECEIVE).await
            } else {
                link.signal(RECEIVE).await
            }
        };
        tokio::select! {
            _ = connection.closed() => return Err(Failure::Cancelled),
            result = timeout(CONFIRM_LIMIT, confirmation) => result.map_err(|_|Failure::Expired)??,
        }
        timeout(TRANSFER_LIMIT, async {
            if sender {
                self.send_profile(&mut link).await
            } else {
                self.receive_profile(&mut link).await
            }
        })
        .await
        .map_err(|_| Failure::Interrupted)??;
        Ok(())
    }

    async fn send_profile(&mut self, link: &mut Link) -> Result<(), Failure> {
        self.emit(Event::Prepare)?;
        let Some(Command::Profile(payload)) = self.requests.recv().await else {
            return Err(Failure::Cancelled);
        };
        if payload.is_empty() || payload.len() > MAX_PROFILE_PLAINTEXT_BYTES as usize {
            return Err(Failure::InvalidProfile);
        }
        link.output
            .write_u32(payload.len() as u32)
            .await
            .map_err(|_| Failure::Interrupted)?;
        link.output
            .write_all(&payload)
            .await
            .map_err(|_| Failure::Interrupted)?;
        drop(payload);
        link.expect(STAGED).await?;
        self.emit(Event::Release)?;
        if !matches!(self.requests.recv().await, Some(Command::Released)) {
            return Err(Failure::Cancelled);
        }
        link.signal(RELEASED).await?;
        link.expect(COMMITTED).await?;
        let _ = link.output.finish();
        Ok(())
    }

    async fn receive_profile(&mut self, link: &mut Link) -> Result<(), Failure> {
        let size = link
            .input
            .read_u32()
            .await
            .map_err(|_| Failure::Interrupted)? as usize;
        if size == 0 || size > MAX_PROFILE_PLAINTEXT_BYTES as usize {
            return Err(Failure::InvalidProfile);
        }
        let mut payload = Zeroizing::new(vec![0u8; size]);
        link.input
            .read_exact(&mut payload)
            .await
            .map_err(|_| Failure::Interrupted)?;
        self.emit(Event::Stage(payload))?;
        if !matches!(self.requests.recv().await, Some(Command::Staged)) {
            return Err(Failure::Cancelled);
        }
        link.signal(STAGED).await?;
        link.expect(RELEASED).await?;
        self.emit(Event::Commit)?;
        if !matches!(self.requests.recv().await, Some(Command::Committed)) {
            return Err(Failure::Interrupted);
        }
        link.signal(COMMITTED).await?;
        let _ = link.output.finish();
        let _ = timeout(Duration::from_secs(2), link.output.stopped()).await;
        Ok(())
    }
}

impl Link {
    async fn signal(&mut self, value: u8) -> Result<(), Failure> {
        self.output
            .write_u8(value)
            .await
            .map_err(|_| Failure::Interrupted)
    }
    async fn expect(&mut self, value: u8) -> Result<(), Failure> {
        if self.input.read_u8().await.ok() == Some(value) {
            Ok(())
        } else {
            Err(Failure::Interrupted)
        }
    }
}

async fn connect(binding: &Binding, ticket: &Ticket, device: &SecretKey) -> Result<Link, Failure> {
    let connection = binding
        .endpoint
        .connect(ticket.endpoint(), ALPN)
        .await
        .map_err(|_| Failure::Unreachable)?;
    let (mut output, mut input) = connection
        .open_bi()
        .await
        .map_err(|_| Failure::Unreachable)?;
    let proof = ticket.proof(&connection, device.public())?;
    for field in [
        device.public().as_bytes().as_slice(),
        &ticket.sign(&proof),
        &proof.sign(device),
    ] {
        output
            .write_all(field)
            .await
            .map_err(|_| Failure::Unreachable)?;
    }
    let mut signature = [0u8; 64];
    input
        .read_exact(&mut signature)
        .await
        .map_err(|_| Failure::Unreachable)?;
    proof.verify(ticket.device(), &signature)?;
    Ok(Link {
        connection,
        output,
        input,
        remote_device: ticket.device(),
        proof,
    })
}

async fn accept(
    accepting: Accepting,
    ticket: &Ticket,
    device: &SecretKey,
) -> Result<Link, Failure> {
    let connection = accepting.await.map_err(|_| Failure::Interrupted)?;
    let (mut output, mut input) = connection
        .accept_bi()
        .await
        .map_err(|_| Failure::Interrupted)?;
    let mut key = [0u8; 32];
    let mut capability = [0u8; 64];
    let mut signature = [0u8; 64];
    for field in [key.as_mut_slice(), &mut capability, &mut signature] {
        input
            .read_exact(field)
            .await
            .map_err(|_| Failure::Interrupted)?;
    }
    let remote_device = PublicKey::from_bytes(&key).map_err(|_| Failure::Interrupted)?;
    if remote_device == device.public() {
        return Err(Failure::SameDevice);
    }
    let proof = ticket.proof(&connection, remote_device)?;
    proof.verify_capability(&capability)?;
    proof.verify(remote_device, &signature)?;
    output
        .write_all(&proof.sign(device))
        .await
        .map_err(|_| Failure::Interrupted)?;
    Ok(Link {
        connection,
        output,
        input,
        remote_device,
        proof,
    })
}
