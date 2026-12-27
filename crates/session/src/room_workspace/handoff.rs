//! The workspace owner alone commits or releases the identity. A failed
//! transfer cannot start the receiver from an uncommitted staging file.
use super::{Controller, DesktopRoomWorkspace, Intent, RoomEvent, RoomRequest, VoiceState};
use crate::handoff::{self, Continuation};
use campfire_application::profile::handoff::{Event, Failure, Request, Role};
use campfire_networking::{
    handoff::{Command, Event as Signal, Transfer},
    identity::PublicKey,
    room::{Invite, RoomContinuation},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, RecvTimeoutError},
};
use std::time::{Duration, Instant};
use tokio::sync::watch;

#[cfg(feature = "test-support")]
pub(super) mod tests;

pub(super) struct Requests {
    pub(super) away: bool,
    state: watch::Receiver<Option<Event>>,
    restart: Arc<AtomicBool>,
}

const BIND_WAIT: Duration = Duration::from_secs(5);

struct WaitingForEndpoint {
    request: Request,
    deadline: Instant,
}

pub(super) struct Coordinator {
    pub(super) away: bool,
    state: watch::Sender<Option<Event>>,
    restart: Arc<AtomicBool>,
    waiting: Option<WaitingForEndpoint>,
    pending: Option<Pending>,
}

struct Verified {
    device: PublicKey,
    account: PublicKey,
    transaction: u64,
}

struct Pending {
    transfer: Transfer,
    role: Role,
    peer: Option<Verified>,
    confirmed: bool,
    allow_microphone: bool,
    snapshot: Option<Continuation>,
    released: bool,
}

impl Pending {
    fn new(transfer: Transfer, role: Role) -> Self {
        Self {
            transfer,
            role,
            peer: None,
            confirmed: false,
            allow_microphone: false,
            snapshot: None,
            released: false,
        }
    }
}

pub(super) fn channel(away: bool) -> (Requests, Coordinator) {
    let (publish, state) = watch::channel(None);
    let restart = Arc::new(AtomicBool::new(false));
    (
        Requests {
            away,
            state,
            restart: restart.clone(),
        },
        Coordinator {
            away,
            state: publish,
            restart,
            waiting: None,
            pending: None,
        },
    )
}

impl DesktopRoomWorkspace {
    /// Read by the composition root after Iced, the worker and both instance
    /// locks have been released. No credentials enter command-line arguments.
    pub fn session_restart(&self) -> Arc<AtomicBool> {
        self.handoff.restart.clone()
    }
}

impl Requests {
    pub(super) fn poll(&mut self) -> Option<Event> {
        if self.restart.load(Ordering::Acquire) {
            return Some(Event::Restart);
        }
        self.state.has_changed().ok().filter(|changed| *changed)?;
        self.state.borrow_and_update().clone()
    }
}

impl Coordinator {
    pub(super) fn busy(&self) -> bool {
        self.waiting.is_some() || self.pending.is_some()
    }

    fn resume_when_bound(
        &mut self,
        binding: bool,
        now: Instant,
    ) -> Result<Option<Request>, Failure> {
        let Some(waiting) = &self.waiting else {
            return Ok(None);
        };
        if now >= waiting.deadline {
            self.waiting = None;
            return Err(Failure::NotReady);
        }
        if binding {
            return Ok(None);
        }
        Ok(self.waiting.take().map(|waiting| waiting.request))
    }

    pub(super) fn released(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.released)
    }
    pub(super) fn restart_pending(&self) -> bool {
        self.restart.load(Ordering::Acquire)
    }
    fn publish(&self, event: Event) {
        self.state.send_replace(Some(event));
    }
    fn restart(&self, output: &super::Output<RoomEvent>) {
        self.restart.store(true, Ordering::Release);
        self.publish(Event::Restart);
        // The confirmation may arrive after the dialog closed and stopped
        // requesting ticks. A committed transfer must still finish.
        output.wake();
    }
}

impl Controller {
    pub(super) fn run_standby(&mut self, requests: Receiver<Intent>) {
        while !self.output.stopping() && !self.handoff.restart_pending() {
            match requests.recv_timeout(Duration::from_millis(75)) {
                Ok(Intent::Handoff(request)) => self.handoff_request(request),
                Err(RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
            self.poll_handoff();
        }
        self.finish_handoff();
        let _ = self.contacts.stop_and_wait();
    }

    fn continuation(&self) -> Result<Option<Continuation>, Failure> {
        let Some(session) = self.room.as_ref() else {
            return Ok(None);
        };
        let invite = session
            .invite
            .as_ref()
            .filter(|_| session.room.is_some())
            .ok_or(Failure::NotReady)?;
        let network = RoomContinuation::capture(&session.members, &session.own_id)
            .ok_or(Failure::NotReady)?;
        Continuation::new(invite, session.voice.state(), network)
            .map(Some)
            .map_err(|_| Failure::InvalidProfile)
    }

    pub(super) fn resume_handoff(&mut self) -> bool {
        let Ok(Some(active)) = handoff::take_resume(&self.paths.settings) else {
            return false;
        };
        self.idle_voice = VoiceState {
            channel: None,
            muted: active.muted,
            deafened: active.deafened,
        };
        self.output.send(RoomEvent::ResumingAdmission);
        if let Some(code) = active.private_invitation {
            match Invite::parse(&code) {
                Ok(invite) if invite.is_private_call() && invite.room_id() == active.room_id => {
                    self.open_session(Some(invite), None, None, Some(active.network));
                }
                _ => {
                    self.output.send(RoomEvent::OpenFailed(
                        campfire_application::room::RoomError::MissingSavedRoom,
                    ));
                    return true;
                }
            }
        } else if let Err(error) =
            self.open_with_continuation(RoomRequest::Saved(active.room_id), Some(active.network))
        {
            self.output.send(RoomEvent::OpenFailed(error));
            return true;
        }
        if let Some(session) = self.room.as_mut() {
            session.resume_voice = active.channel;
        }
        true
    }

    pub(super) fn handoff_request(&mut self, request: Request) {
        if self.handoff.released() || self.handoff.restart_pending() {
            return;
        }
        if let Err(error) = self.process_handoff(request) {
            self.fail_handoff(error);
        }
    }

    fn process_handoff(&mut self, request: Request) -> Result<(), Failure> {
        let directory = &self.paths.settings;
        match request {
            Request::Cancel => {
                self.finish_handoff();
                self.handoff.state.send_replace(None);
                return Ok(());
            }
            Request::Confirm {
                transaction,
                allow_microphone,
            } => {
                let Some(pending) = self.handoff.pending.as_mut().filter(|pending| {
                    !pending.confirmed
                        && pending
                            .peer
                            .as_ref()
                            .is_some_and(|peer| peer.transaction == transaction)
                }) else {
                    return Ok(());
                };
                pending.transfer.send(Command::Confirm)?;
                pending.confirmed = true;
                pending.allow_microphone = allow_microphone;
                return Ok(());
            }
            _ => {}
        }
        if self.handoff.busy() {
            return Ok(());
        }
        if self.updates.installing() {
            return Err(Failure::Busy);
        }
        // Startup of the shared UDP endpoint runs independently of the UI.
        // Hold one request in memory without blocking the room or retrying any
        // connection, code comparison or commit that has already started.
        if matches!(request, Request::Offer | Request::Connect(_))
            && self.contacts.handoff_binding_in_progress()
        {
            self.handoff.waiting = Some(WaitingForEndpoint {
                request,
                deadline: Instant::now() + BIND_WAIT,
            });
            return Ok(());
        }
        handoff::available(directory).map_err(|_| Failure::Busy)?;
        match request {
            Request::Offer if !self.handoff.away => {
                self.continuation()?;
                let key = handoff::device_key(directory).map_err(|_| Failure::Storage)?;
                let (invitation, transfer) = self.contacts.offer_handoff(key)?;
                self.handoff.pending = Some(Pending::new(transfer, Role::Send));
                self.handoff.publish(Event::Offered(invitation));
            }
            Request::Connect(invitation) if self.room.is_none() => {
                let key = handoff::device_key(directory).map_err(|_| Failure::Storage)?;
                let transfer = self.contacts.receive_handoff(key, invitation)?;
                self.handoff.pending = Some(Pending::new(transfer, Role::Receive));
            }
            Request::RecoverHere if self.handoff.away => {
                handoff::recover(directory).map_err(|_| Failure::Storage)?;
                self.handoff.restart(&self.output);
            }
            _ => return Err(Failure::Busy),
        }
        Ok(())
    }

    pub(super) fn poll_handoff(&mut self) {
        if self.handoff.waiting.is_some() {
            match self
                .handoff
                .resume_when_bound(self.contacts.handoff_binding_in_progress(), Instant::now())
            {
                Ok(Some(request)) => self.handoff_request(request),
                Ok(None) => {}
                Err(error) => self.fail_handoff(error),
            }
            return;
        }
        let Some(mut pending) = self.handoff.pending.take() else {
            return;
        };
        let signal = pending.transfer.poll();
        let result = if let Some(signal) = signal {
            self.process_signal(&mut pending, signal)
        } else {
            Ok(())
        };
        self.handoff.pending = Some(pending);
        if let Err(error) = result {
            self.fail_handoff(error)
        }
    }

    fn process_signal(&mut self, pending: &mut Pending, signal: Signal) -> Result<(), Failure> {
        let directory = &self.paths.settings;
        match signal {
            Signal::Compare {
                device,
                account,
                code,
            } => {
                if pending.role == Role::Receive {
                    handoff::can_receive(directory, &self.settings, account)?;
                } else if handoff::account(directory).map_err(|_| Failure::Storage)?
                    != Some(account)
                {
                    return Err(Failure::NotReady);
                }
                let transaction = rand::random();
                pending.peer = Some(Verified {
                    device,
                    account,
                    transaction,
                });
                self.handoff.publish(Event::Compare {
                    transaction,
                    role: pending.role,
                    code,
                });
            }
            Signal::Failed(error) => return Err(error),
            Signal::Complete if pending.released => self.handoff.restart(&self.output),
            _ if !pending.confirmed || pending.released => return Err(Failure::Interrupted),
            Signal::Prepare if pending.role == Role::Send => {
                self.handoff.publish(Event::Transferring);
                let peer = pending.peer.as_ref().ok_or(Failure::Interrupted)?;
                pending.snapshot = self.continuation()?;
                let payload = handoff::export(
                    &self.paths,
                    &self.settings,
                    peer.device,
                    pending.snapshot.clone(),
                    self.room
                        .as_ref()
                        .map_or(&[], |room| room.members.as_slice()),
                )
                .map_err(|_| Failure::InvalidProfile)?;
                pending.transfer.send(Command::Profile(payload))?;
            }
            Signal::Stage(payload) if pending.role == Role::Receive && self.room.is_none() => {
                self.handoff.publish(Event::Transferring);
                let peer = pending.peer.as_ref().ok_or(Failure::Interrupted)?;
                handoff::stage(
                    directory,
                    &self.settings,
                    payload,
                    peer.device,
                    peer.account,
                    pending.allow_microphone,
                )?;
                pending.transfer.send(Command::Staged)?;
            }
            Signal::Release if pending.role == Role::Send => {
                if self.continuation()? != pending.snapshot {
                    return Err(Failure::Busy);
                }
                let device = pending.peer.as_ref().ok_or(Failure::Interrupted)?.device;
                handoff::park(directory, device).map_err(|_| Failure::Storage)?;
                pending.released = true;
                // Drop the voice and capture workers before the peer is ever
                // allowed to use the account. Contacts keep QUIC alive for ACK.
                self.leave_room();
                pending.transfer.send(Command::Released)?;
            }
            Signal::Commit if pending.role == Role::Receive && self.room.is_none() => {
                handoff::commit(directory).map_err(|_| Failure::Storage)?;
                pending.released = true;
                pending.transfer.send(Command::Committed)?;
            }
            _ => return Err(Failure::Interrupted),
        }
        Ok(())
    }

    fn fail_handoff(&mut self, error: Failure) {
        if self.handoff.released() {
            // The final confirmation may have been lost. The local journal,
            // not a timeout, decides which device can join after restart.
            self.handoff.restart(&self.output);
        } else {
            self.finish_handoff();
            self.handoff.publish(Event::Failed(error));
        }
    }

    pub(super) fn finish_handoff(&mut self) {
        self.handoff.waiting = None;
        if let Some(pending) = self.handoff.pending.take()
            && pending.role == Role::Receive
            && !pending.released
        {
            let _ = handoff::discard_stage(&self.paths.settings);
        }
    }
}

#[test]
fn startup_defers_only_one_handoff_and_releases_the_invitation_on_timeout() {
    use campfire_application::profile::handoff::Invitation;
    let (_, mut coordinator) = channel(false);
    let start = Instant::now();
    let request = || WaitingForEndpoint {
        request: Request::Connect(Invitation::from_input("synthetic".into())),
        deadline: start + BIND_WAIT,
    };
    coordinator.waiting = Some(request());
    assert!(coordinator.busy());
    assert!(
        coordinator
            .resume_when_bound(true, start)
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        coordinator.resume_when_bound(false, start),
        Ok(Some(Request::Connect(_)))
    ));
    assert!(!coordinator.busy());
    assert!(
        coordinator
            .resume_when_bound(false, start)
            .unwrap()
            .is_none()
    );
    coordinator.waiting = Some(request());
    assert!(matches!(
        coordinator.resume_when_bound(true, start + BIND_WAIT),
        Err(Failure::NotReady)
    ));
    assert!(!coordinator.busy());
    assert!(
        coordinator
            .resume_when_bound(false, start + BIND_WAIT)
            .unwrap()
            .is_none()
    );
}
