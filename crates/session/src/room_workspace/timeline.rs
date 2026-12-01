use super::{Controller, HistoryService, RoomEvent, Session, TextChannel};
use campfire_application::chat::timeline::{Anchor, Error, Request, Window};
use campfire_infrastructure::history::rooms::HistoryRecord;
use campfire_networking::chat::replies::ReplyReference;
use std::{
    ops::Range,
    sync::mpsc::{self, Receiver, TryRecvError},
};

const WINDOW_LENGTH: usize = 96;
const OVERLAP: usize = 24;

struct Records {
    channel: TextChannel,
    records: Vec<HistoryRecord<ReplyReference>>,
    has_older: bool,
    has_newer: bool,
}

struct Reading {
    request: Request,
    receive: Receiver<Result<Records, Error>>,
}

#[derive(Default)]
pub(super) struct Reads {
    active: Option<Reading>,
    pending: Option<Request>,
}

#[derive(Clone, Copy)]
enum Direction {
    Older,
    Newer,
    Center,
}

fn bounds(total: usize, anchor: usize, direction: Direction) -> Range<usize> {
    match direction {
        Direction::Older => {
            let end = (anchor + OVERLAP).min(total);
            end.saturating_sub(WINDOW_LENGTH)..end
        }
        Direction::Newer => {
            let start = anchor.saturating_sub(OVERLAP - 1);
            start..(start + WINDOW_LENGTH).min(total)
        }
        Direction::Center => {
            let start = anchor
                .saturating_sub(WINDOW_LENGTH / 2)
                .min(total.saturating_sub(WINDOW_LENGTH));
            start..(start + WINDOW_LENGTH).min(total)
        }
    }
}

impl Session {
    fn start_timeline(&self, request: Request, history: HistoryService) -> Result<Reading, Error> {
        let room_id = self
            .room
            .as_ref()
            .map(|room| room.id.clone())
            .ok_or(Error::Unavailable)?;
        let (target, direction) = match &request.anchor {
            Anchor::Before(target) => (target, Direction::Older),
            Anchor::After(target) => (target, Direction::Newer),
            Anchor::At(target) => (target, Direction::Center),
        };
        let key = campfire_networking::chat::MessageKey::from_parts(
            &target.author_id,
            &target.message_id,
        );
        let (channel, ordinal) = self.index.location(&key).ok_or(Error::Unavailable)?;
        if channel != request.channel {
            return Err(Error::Unavailable);
        }
        let rows = self.index.rows(channel);
        let range = bounds(rows.len(), ordinal, direction);
        let has_older = range.start > 0;
        let has_newer = range.end < rows.len();
        let rows = rows[range].to_vec();
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("campfire-history-viewport".into())
            .spawn(move || {
                let result = history
                    .timeline_rows(&room_id, &rows)
                    .map(|records| Records {
                        channel,
                        records,
                        has_older,
                        has_newer,
                    })
                    .map_err(|error| {
                        eprintln!("chat history viewport: {error:#}");
                        Error::Read
                    });
                let _ = send.send(result);
            })
            .map_err(|_| Error::Read)?;
        Ok(Reading { request, receive })
    }
}

impl Controller {
    pub(super) fn read_timeline(&mut self, request: Request) {
        if let Some(session) = self
            .room
            .as_mut()
            .filter(|session| session.connection.identity() == request.session)
        {
            session.timeline.pending = Some(request);
        } else {
            self.output.send(RoomEvent::Timeline {
                request,
                result: Err(Error::Unavailable),
            });
        }
    }

    pub(super) fn poll_timeline(&mut self) {
        let Some(session) = &mut self.room else {
            return;
        };
        if let Some(reading) = &session.timeline.active {
            let result = match reading.receive.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => Err(Error::Read),
                Err(TryRecvError::Empty) => return,
            };
            let reading = session.timeline.active.take().expect("active history read");
            let result = result.map(|data| {
                let has_newer = data.has_newer
                    || data.records.last().is_some_and(|last| {
                        session
                            .index
                            .location(&campfire_networking::chat::MessageKey::from(&last.message))
                            .is_some_and(|(_, ordinal)| {
                                ordinal + 1 < session.index.rows(data.channel).len()
                            })
                    });
                Window {
                    channel: data.channel,
                    messages: data
                        .records
                        .into_iter()
                        .map(|record| session.message_view(record.message))
                        .collect(),
                    has_older: data.has_older,
                    has_newer,
                }
            });
            self.output.send(RoomEvent::Timeline {
                request: reading.request,
                result,
            });
        }
        if let Some(request) = session.timeline.pending.take() {
            match session.start_timeline(request.clone(), self.history.clone()) {
                Ok(reading) => session.timeline.active = Some(reading),
                Err(error) => self.output.send(RoomEvent::Timeline {
                    request,
                    result: Err(error),
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_windows_overlap_both_edges_and_reach_the_entire_history() {
        assert_eq!(bounds(1_000, 960, Direction::Older), 888..984);
        assert_eq!(bounds(1_000, 983, Direction::Newer), 960..1_000);
        assert_eq!(bounds(1_000, 8, Direction::Older), 0..32);
        assert_eq!(bounds(1_000, 25, Direction::Center), 0..96);
        assert_eq!(bounds(12, 8, Direction::Newer), 0..12);
    }
}
