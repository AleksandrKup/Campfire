use super::{
    Reply,
    archive::{ArchiveHit, ArchiveKey, ArchivePage, SearchMatches},
    search_query::SearchPredicate,
};
use campfire_application::chat::history_search::{
    ArchivedMessage, Direction, Found, HistorySearch, Match, Page, Request, Scope, SearchError,
};
use campfire_application::history::archive::ArchiveSearch;
use campfire_domain::chat::ChatMessage;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
};

type Archive<R> = dyn ArchiveSearch<
        Message = ChatMessage<R>,
        Matches = SearchMatches,
        Cursor = ArchiveKey,
        Page = ArchivePage<R>,
        Hit = ArchiveHit<R>,
    >;

/// Cancellable background searches over an archive, with a single result in flight.
pub struct FilesystemHistorySearch<R: Reply> {
    history: Arc<Archive<R>>,
    current: Option<SearchSnapshot<R>>,
    worker: Option<Worker<R>>,
}

struct ArchiveIndex {
    names: HashMap<String, String>,
    matches: SearchMatches,
}

struct SearchSnapshot<R: Reply> {
    index: Arc<ArchiveIndex>,
    page: ArchivePage<R>,
    cursors: Vec<ArchiveKey>,
}

enum Work<R: Reply> {
    Search(SearchSnapshot<R>, Page),
    Page(ArchivePage<R>, Option<ArchiveKey>, Page),
    Context(Vec<ArchivedMessage>),
}

struct Worker<R: Reply> {
    receiver: Receiver<Result<Work<R>, SearchError>>,
    cancelled: Arc<AtomicBool>,
}

impl<R: Reply> Drop for Worker<R> {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl<R: Reply> FilesystemHistorySearch<R> {
    pub fn new(history: Arc<Archive<R>>) -> Self {
        Self {
            history,
            current: None,
            worker: None,
        }
    }

    fn spawn(
        &mut self,
        task: impl FnOnce(&Archive<R>, &AtomicBool) -> Result<Work<R>, SearchError> + Send + 'static,
    ) -> Result<(), SearchError> {
        let history = self.history.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("campfire-history-search".into())
            .spawn(move || {
                let _ = sender.send(task(history.as_ref(), &worker_cancelled));
            })
            .map_err(|_| SearchError::CouldNotStart)?;
        self.worker = Some(Worker {
            receiver,
            cancelled,
        });
        Ok(())
    }
}

impl<R: Reply> HistorySearch for FilesystemHistorySearch<R> {
    fn start(&mut self, request: Request) -> Result<(), SearchError> {
        self.cancel();
        let (rooms, only_room) = match request.scope {
            Scope::Room(room) => {
                let only_room = room.id.clone();
                (vec![room], Some(only_room))
            }
            Scope::All(rooms) => (rooms, None),
        };
        let names = rooms.into_iter().map(|room| (room.id, room.name)).collect();
        self.spawn(move |history, cancelled| {
            let predicate = SearchPredicate::new(&request.filters, jiff::tz::TimeZone::system())?;
            let matches = history.find_archive_matches(
                &|message| predicate.matches(message),
                cancelled,
                only_room.as_deref(),
            )?;
            let page = history.archive_page(&matches, &names, None, cancelled)?;
            let view = view_page(&page, &names, 1);
            Ok(Work::Search(
                SearchSnapshot {
                    index: Arc::new(ArchiveIndex { names, matches }),
                    page,
                    cursors: Vec::new(),
                },
                view,
            ))
        })
    }

    fn page(&mut self, direction: Direction) -> Result<(), SearchError> {
        let available = self.current.as_ref().ok_or(SearchError::Interrupted)?;
        if self.worker.is_some() {
            return Err(SearchError::Interrupted);
        }
        let (before, append) = match direction {
            Direction::Newer if !available.cursors.is_empty() => {
                (available.cursors.iter().rev().nth(1).cloned(), None)
            }
            Direction::Older if available.page.has_older => {
                let cursor = available
                    .page
                    .hits
                    .last()
                    .ok_or(SearchError::Interrupted)?
                    .key
                    .clone();
                (Some(cursor.clone()), Some(cursor))
            }
            _ => return Err(SearchError::Interrupted),
        };
        let index = available.index.clone();
        let number = match direction {
            Direction::Newer => available.cursors.len(),
            Direction::Older => available.cursors.len() + 2,
        };
        self.spawn(move |history, cancelled| {
            let page =
                history.archive_page(&index.matches, &index.names, before.as_ref(), cancelled)?;
            let view = view_page(&page, &index.names, number);
            Ok(Work::Page(page, append, view))
        })
    }

    fn context(&mut self, match_index: usize) -> Result<(), SearchError> {
        if self.worker.is_some() {
            return Err(SearchError::Interrupted);
        }
        let hit = self
            .current
            .as_ref()
            .and_then(|current| current.page.hits.get(match_index))
            .ok_or(SearchError::Interrupted)?
            .clone();
        self.spawn(move |history, cancelled| {
            let messages = history.archive_context(&hit, cancelled)?;
            Ok(Work::Context(messages.iter().map(view_message).collect()))
        })
    }

    fn poll(&mut self) -> Option<Result<Found, SearchError>> {
        let result = self.worker.as_ref()?.receiver.try_recv();
        let result = match result {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(SearchError::Interrupted),
        };
        self.worker = None;
        Some(result.and_then(|result| match result {
            Work::Search(snapshot, page) => {
                self.current = Some(snapshot);
                Ok(Found::Page(page))
            }
            Work::Page(page, cursor, view) => {
                let snapshot = self.current.as_mut().ok_or(SearchError::Interrupted)?;
                if let Some(cursor) = cursor {
                    snapshot.cursors.push(cursor);
                } else {
                    snapshot.cursors.pop();
                }
                snapshot.page = page;
                Ok(Found::Page(view))
            }
            Work::Context(messages) => Ok(Found::Context(messages)),
        }))
    }

    fn cancel(&mut self) {
        self.worker = None;
        self.current = None;
    }
}

fn view_page<R: Reply>(
    page: &ArchivePage<R>,
    names: &HashMap<String, String>,
    number: usize,
) -> Page {
    Page {
        matches: page
            .hits
            .iter()
            .map(|hit| {
                let message = &hit.message;
                let snippet: String = message
                    .text
                    .chars()
                    .take(120)
                    .map(|character| {
                        if character.is_whitespace() {
                            ' '
                        } else {
                            character
                        }
                    })
                    .collect();
                Match {
                    room_id: hit.room_id().to_owned(),
                    channel: message.channel,
                    target: campfire_application::chat::room_actions::MessageTarget {
                        author_id: message.author.clone(),
                        message_id: message.id.clone(),
                    },
                    room_name: if names.contains_key(hit.room_id()) {
                        hit.room_name.clone()
                    } else {
                        String::new()
                    },
                    snippet: if snippet.is_empty() {
                        message
                            .files()
                            .next()
                            .map_or(snippet, |file| file.name.clone())
                    } else {
                        snippet
                    },
                    message: view_message(message),
                }
            })
            .collect(),
        number,
        total: page.total,
        has_older: page.has_older,
        skipped_lines: page.skipped_lines,
        unavailable_files: page.unavailable_files,
    }
}

fn view_message<R>(message: &ChatMessage<R>) -> ArchivedMessage {
    ArchivedMessage {
        timestamp: message.timestamp,
        author: message.name.clone(),
        text: message.text.clone(),
        attachments: message.file_names(),
        media: message.media.as_ref().map(Into::into),
    }
}
