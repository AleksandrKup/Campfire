//! A congested chat archive must not stall voice routes, viewing or calls.
//! Both streams belong to the same admitted QUIC connection. The first
//! bidirectional stream carries control, the second is negotiated before
//! the attachment service begins accepting file requests.
use super::{Connection, InternalRoomEvent, RoomMessage, read_wire, write_wire};
use anyhow::{Result, ensure};
use campfire_application::history::HistoryWriteState;
use iroh::endpoint::{RecvStream, SendStream};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::sync::mpsc;

const LINK_QUEUE: usize = 128;
const LEGACY_CHAT_RESERVE: usize = 8;
const CHAT_HEADER: &[u8; 4] = b"CFM1";

#[derive(Clone)]
pub(in crate::room) struct ChatIntake {
    pub(in crate::room) history: Option<crate::history::HistoryService>,
    pub(in crate::room) destination: mpsc::Sender<crate::room::Event>,
    pub(in crate::room) edits_full: Arc<AtomicBool>,
}

impl ChatIntake {
    fn blocked(&self) -> bool {
        self.edits_full.load(Ordering::Acquire)
            || self
                .history
                .as_ref()
                .is_some_and(|history| history.write_state() == HistoryWriteState::Full)
    }

    // Reserve room in the archive queue before reaching the actor. A remote
    // backlog must not block that actor on a disk write. Leave space for a
    // local message and its completion events.
    async fn reserve(&self) -> Result<mpsc::OwnedPermit<crate::room::Event>> {
        loop {
            if self.destination.is_closed() {
                anyhow::bail!("room closed");
            }
            if !self.blocked()
                && self.destination.capacity() > 8
                && let Ok(permit) = self.destination.clone().try_reserve_owned()
            {
                return Ok(permit);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

pub(super) async fn open_chat(
    connection: &Connection,
    outgoing: bool,
    negotiated: bool,
) -> Result<Option<(SendStream, RecvStream)>> {
    if !negotiated {
        return Ok(None);
    }
    let streams = if outgoing {
        let (mut send, receive) = connection.open_bi().await?;
        // Opening a QUIC stream alone does not make it visible to the peer.
        send.write_all(CHAT_HEADER).await?;
        (send, receive)
    } else {
        let (send, mut receive) = connection.accept_bi().await?;
        let mut header = [0; CHAT_HEADER.len()];
        receive.read_exact(&mut header).await?;
        ensure!(&header == CHAT_HEADER, "unexpected chat stream");
        (send, receive)
    };
    Ok(Some(streams))
}

fn is_chat(message: &RoomMessage) -> bool {
    matches!(
        message,
        RoomMessage::Text(_) | RoomMessage::ChangeMessage(_) | RoomMessage::Reaction(_)
    )
}

pub(super) struct Wire {
    send: SendStream,
    receive: RecvStream,
    outgoing: mpsc::Receiver<RoomMessage>,
}

impl Wire {
    pub(super) fn channel(
        (send, receive): (SendStream, RecvStream),
    ) -> (mpsc::Sender<RoomMessage>, Self) {
        let (sender, outgoing) = mpsc::channel(LINK_QUEUE);
        (
            sender,
            Self {
                send,
                receive,
                outgoing,
            },
        )
    }

    async fn write(
        mut stream: SendStream,
        mut outgoing: mpsc::Receiver<RoomMessage>,
    ) -> Result<()> {
        while let Some(message) = outgoing.recv().await {
            write_wire(&mut stream, &message).await?;
        }
        Ok(())
    }
}

pub(super) struct Inbox<'a> {
    pub(super) id: &'a str,
    pub(super) connection_id: usize,
    pub(super) internal: &'a mpsc::Sender<InternalRoomEvent>,
    pub(super) intake: ChatIntake,
}

impl Inbox<'_> {
    async fn forward(&self, message: RoomMessage) -> Result<()> {
        let event = if is_chat(&message) {
            let permit = self.intake.reserve().await?;
            InternalRoomEvent::Chat(self.id.to_owned(), self.connection_id, message, permit)
        } else {
            InternalRoomEvent::Received(self.id.to_owned(), self.connection_id, message)
        };
        self.internal.send(event).await?;
        Ok(())
    }

    async fn read(&self, mut stream: RecvStream, chat: bool) -> Result<()> {
        loop {
            let message = read_wire(&mut stream).await?;
            ensure!(is_chat(&message) == chat, "unexpected room stream");
            self.forward(message).await?;
        }
    }

    // Older versions use a single reliable stream. Read ahead by a bounded
    // number of chat records so an occasional slow write doesn't freeze calls.
    // Once that reserve fills, apply backpressure instead of losing records.
    async fn read_legacy(&self, mut stream: RecvStream) -> Result<()> {
        let (pending, mut backlog) = mpsc::channel(LEGACY_CHAT_RESERVE);
        let reader = async move {
            loop {
                let message = read_wire(&mut stream).await?;
                if is_chat(&message) {
                    pending.send(message).await?;
                } else {
                    self.forward(message).await?;
                }
            }
        };
        let delivery = async {
            while let Some(message) = backlog.recv().await {
                self.forward(message).await?;
            }
            Ok(())
        };
        tokio::pin!(delivery);
        tokio::select! {
            result = reader => {
                // A FIN closes this direction of the stream, not the room.
                // The reader has dropped its sender. Drain the bounded prefix
                // of complete records in order before announcing disconnect.
                // An actual connection close still cancels the entire inbox.
                delivery.await?;
                result
            },
            result = &mut delivery => result,
        }
    }

    pub(super) async fn run(
        &self,
        roster: RoomMessage,
        control: Wire,
        chat: Option<Wire>,
    ) -> Result<()> {
        self.forward(roster).await?;
        let control_writer = Wire::write(control.send, control.outgoing);
        if let Some(chat) = chat {
            tokio::select! {
                result = self.read(control.receive, false) => result,
                result = self.read(chat.receive, true) => result,
                result = control_writer => result,
                result = Wire::write(chat.send, chat.outgoing) => result,
            }
        } else {
            tokio::select! {
                result = self.read_legacy(control.receive) => result,
                result = control_writer => result,
            }
        }
    }
}
