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
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

const LINK_QUEUE: usize = 128;
const LEGACY_CHAT_RESERVE: usize = 8;
pub(in crate::room) const CHAT_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
const CHAT_HEADER: &[u8; 4] = b"CFM1";

#[derive(Clone)]
pub(in crate::room) struct ChatIntake {
    pub(in crate::room) history: Option<crate::history::HistoryService>,
    pub(in crate::room) destination: mpsc::Sender<crate::room::Event>,
    pub(in crate::room) edits_full: Arc<AtomicBool>,
    pub(in crate::room) shutdown: tokio::sync::watch::Receiver<bool>,
}

impl ChatIntake {
    pub(in crate::room) fn blocked(&self) -> bool {
        self.edits_full.load(Ordering::Acquire) || self.history_full()
    }

    fn history_full(&self) -> bool {
        self.history
            .as_ref()
            .is_some_and(|history| history.write_state() == HistoryWriteState::Full)
    }

    // Reserve actual archive capacity before reaching the actor. The room
    // owns the storage delay after validation, not the peer's connection.
    // Leave space for a local message and its completion events.
    pub(in crate::room) async fn reserve(&self) -> Result<mpsc::OwnedPermit<crate::room::Event>> {
        loop {
            if self.destination.is_closed() {
                anyhow::bail!("room closed");
            }
            // The retry backlog belongs to the whole profile. Reopening or
            // changing rooms must not create new space on a still-full disk.
            if !self.history_full()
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
        mut finish: Option<(usize, watch::Receiver<super::FinalRevisions>)>,
    ) -> Result<()> {
        let mut last_chat = None;
        let mut final_changes = None;
        loop {
            let next = if final_changes.is_none()
                && let Some((id, closing)) = &mut finish
            {
                tokio::select! {
                    changed = closing.changed() => {
                        changed?;
                        let Some(changes) = closing.borrow().get(id).cloned() else {
                            return Ok(());
                        };
                        final_changes = Some(changes);
                        outgoing.close();
                        continue;
                    }
                    message = outgoing.recv() => message,
                }
            } else {
                outgoing.recv().await
            };
            let Some(message) = next else { break };
            // Only interrupt the wait between records. A partly transmitted
            // length prefix or payload cannot be safely resumed.
            write_wire(&mut stream, &message).await?;
            if is_chat(&message) {
                last_chat = Some(Instant::now());
            }
        }
        if let Some(changes) = final_changes {
            // The final batch follows the queued records even when the link
            // queue was full at the instant the user closed the room.
            for change in changes.iter() {
                write_wire(&mut stream, &RoomMessage::ChangeMessage(change.clone())).await?;
            }
            if !changes.is_empty()
                || last_chat.is_some_and(|sent| sent.elapsed() < CHAT_DRAIN_TIMEOUT)
            {
                stream.finish()?;
                // This confirms transport receipt, not persistence at the peer.
                let _ = stream.stopped().await?;
            }
        }
        // The room waits once for all receivers, including any slow links.
        drop(finish);
        Ok(())
    }
}

pub(super) struct Inbox<'a> {
    pub(super) id: &'a str,
    pub(super) connection: &'a Connection,
    pub(super) internal: &'a mpsc::Sender<InternalRoomEvent>,
    pub(super) intake: ChatIntake,
}

impl Inbox<'_> {
    async fn forward(&self, message: RoomMessage) -> Result<()> {
        let connection_id = self.connection.stable_id();
        let event = if is_chat(&message) {
            let permit = self.intake.reserve().await?;
            InternalRoomEvent::Chat(self.id.to_owned(), connection_id, message, permit)
        } else {
            InternalRoomEvent::Received(self.id.to_owned(), connection_id, message)
        };
        self.internal.send(event).await?;
        Ok(())
    }

    async fn read_control(&self, mut stream: RecvStream) -> Result<()> {
        loop {
            let message = read_wire(&mut stream).await?;
            ensure!(!is_chat(&message), "unexpected room stream");
            self.forward(message).await?;
        }
    }

    async fn read_chat(
        &self,
        mut stream: RecvStream,
        pending: mpsc::Sender<RoomMessage>,
        legacy: bool,
    ) -> Result<()> {
        loop {
            // Once decoded, a record must enter the queue without another
            // cancellation point, even when the writer is waiting for space.
            let slot = pending.reserve().await?;
            let message = read_wire(&mut stream).await?;
            if is_chat(&message) {
                slot.send(message);
            } else {
                ensure!(legacy, "unexpected room stream");
                drop(slot);
                self.forward(message).await?;
            }
        }
    }

    async fn transfer(
        &self,
        control: Wire,
        chat: Option<Wire>,
        pending: mpsc::Sender<RoomMessage>,
        finish_writes: watch::Receiver<super::FinalRevisions>,
    ) -> Result<()> {
        let finish_writes = (self.connection.stable_id(), finish_writes);
        if let Some(chat) = chat {
            tokio::select! {
                result = self.read_control(control.receive) => result,
                result = self.read_chat(chat.receive, pending, false) => result,
                result = Wire::write(control.send, control.outgoing, None) => result,
                result = Wire::write(chat.send, chat.outgoing, Some(finish_writes)) => result,
            }
        } else {
            tokio::select! {
                result = self.read_chat(control.receive, pending, true) => result,
                result = Wire::write(control.send, control.outgoing, Some(finish_writes)) => result,
            }
        }
    }

    pub(super) async fn run(
        &self,
        roster: RoomMessage,
        control: Wire,
        chat: Option<Wire>,
        finish_writes: watch::Receiver<super::FinalRevisions>,
    ) -> Result<()> {
        self.forward(roster).await?;
        // Both readers reserve one slot before decoding. On a shared stream,
        // keep it available even with eight queued chats and one in delivery.
        // Controls reuse it until the next chat fills it and pauses the reader.
        // That last record then belongs to the same ordered drain as the rest.
        let read_ahead = if chat.is_none() {
            LEGACY_CHAT_RESERVE
        } else {
            0
        };
        let (pending, mut backlog) = mpsc::channel(read_ahead + 1);
        let delivery = async {
            while let Some(message) = backlog.recv().await {
                self.forward(message).await?;
            }
            Ok(())
        };
        tokio::pin!(delivery);
        let mut shutdown = self.intake.shutdown.clone();
        let result = tokio::select! {
            result = self.transfer(control, chat, pending, finish_writes) => result,
            _ = self.connection.closed() => Ok(()),
            result = &mut delivery => return result,
        };
        // The transfer (including its sole sender) is gone. Keep the same
        // delivery future so the record waiting for a permit is not lost.
        // One deadline for the entire tail bounds disconnect latency.
        if super::may_finish_chat(self.connection) {
            tokio::select! {
                _ = shutdown.wait_for(|stopping| *stopping) => return Ok(()),
                drained = tokio::time::timeout(CHAT_DRAIN_TIMEOUT, delivery) => drained??,
            }
        }
        result
    }
}
