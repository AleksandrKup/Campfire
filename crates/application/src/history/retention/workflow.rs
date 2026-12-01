use super::{CleanupEvent, Error, Event, Request, RetentionPeriod, Status, Summary};
use crate::history::{CleanupHistory, CleanupJob, HistoryError, RetentionSettings};
use std::time::{Duration, Instant};

const DAILY: Duration = Duration::from_secs(86_400);
const RETRY: Duration = Duration::from_secs(30);
const EVENTS_PER_POLL: usize = 24;

/// Opening a room temporarily suspends cleanup while its timeline is initialized.
pub enum ActiveRoom<'room> {
    Closed,
    Opening,
    Open(&'room str),
}

pub enum Output {
    Event(Event),
    Diagnostic {
        operation: &'static str,
        cause: HistoryError,
    },
}

/// Owns the retention policy and schedule. The workspace drives it from its worker.
pub struct Controller {
    policy: Box<dyn RetentionSettings + Send>,
    period: RetentionPeriod,
    available: bool,
    job: Option<Box<dyn CleanupJob>>,
    next_run: Instant,
    retry_rooms: Option<Vec<String>>,
    deferred_room: Option<String>,
}

impl Controller {
    pub fn load(
        policy: Box<dyn RetentionSettings + Send>,
        now: Instant,
        mut emit: impl FnMut(Output),
    ) -> Self {
        let (period, available) = match policy.load_period() {
            Ok(period) => (period, true),
            Err(cause) => {
                emit(Output::Diagnostic {
                    operation: "history retention settings",
                    cause,
                });
                (RetentionPeriod::Forever, false)
            }
        };
        Self {
            policy,
            period,
            available,
            job: None,
            next_run: now,
            retry_rooms: None,
            deferred_room: None,
        }
    }

    pub fn status(&self) -> Status {
        Status {
            period: self.period,
            available: self.available,
            cleaning: self.job.is_some(),
            retrying: self.retry_rooms.is_some() || self.deferred_room.is_some(),
        }
    }

    pub fn submit(&mut self, request: Request, now: Instant, mut emit: impl FnMut(Output)) {
        let result = if !self.available {
            Err(Error::Disabled)
        } else {
            match request {
                Request::SetPeriod(period) => self.change_period(period, now, &mut emit),
                Request::RunNow if !self.enabled() => Err(Error::Disabled),
                Request::RunNow if self.job.is_some() => Err(Error::Busy),
                Request::RunNow => {
                    self.next_run = now;
                    self.retry_rooms = None;
                    Ok(())
                }
            }
        };
        emit(Output::Event(Event::Status(self.status())));
        emit(Output::Event(Event::Requested(result)));
    }

    fn change_period(
        &mut self,
        period: RetentionPeriod,
        now: Instant,
        emit: &mut impl FnMut(Output),
    ) -> Result<(), Error> {
        self.stop(&mut *emit);
        self.next_run = now;
        self.retry_rooms = None;
        self.deferred_room = None;
        match self.policy.save_period(period) {
            Ok(()) => {
                self.period = period;
                Ok(())
            }
            Err(cause) => {
                emit(Output::Diagnostic {
                    operation: "history retention policy save",
                    cause,
                });
                self.period = RetentionPeriod::Forever;
                Err(Error::SavePolicy)
            }
        }
    }

    /// Finish replacements before the room actor reads its archive offsets.
    pub fn before_open(&mut self, now: Instant, mut emit: impl FnMut(Output)) {
        if self.job.is_some() {
            self.stop(&mut emit);
            self.next_run = now;
            self.retry_rooms = None;
            emit(Output::Event(Event::Status(self.status())));
        }
    }

    pub fn stop(&mut self, mut emit: impl FnMut(Output)) {
        if let Some(job) = self.job.take() {
            for event in job.stop_and_drain() {
                if let CleanupEvent::Pruned { room_id } = event {
                    emit(Output::Event(Event::ArchiveChanged { room_id }));
                }
            }
        }
    }

    pub fn poll(
        &mut self,
        archive: &dyn CleanupHistory,
        room: ActiveRoom<'_>,
        now: impl Fn() -> Instant,
        mut emit: impl FnMut(Output),
    ) {
        let before = self.status();
        self.poll_job(&now, &mut emit);
        self.maybe_start(archive, room, now(), &mut emit);
        if before != self.status() {
            emit(Output::Event(Event::Status(self.status())));
        }
    }

    fn poll_job(&mut self, now: &impl Fn() -> Instant, emit: &mut impl FnMut(Output)) {
        for _ in 0..EVENTS_PER_POLL {
            let Some(job) = self.job.as_ref() else {
                break;
            };
            match job.poll() {
                Ok(None) => break,
                Ok(Some(CleanupEvent::Pruned { room_id })) => {
                    emit(Output::Event(Event::ArchiveChanged { room_id }));
                }
                Ok(Some(CleanupEvent::Finished(summary))) => {
                    self.stop(&mut *emit);
                    if !summary.busy_rooms.is_empty() {
                        self.retry_rooms = Some(summary.busy_rooms);
                        self.next_run = now() + RETRY;
                    }
                    emit(Output::Event(Event::Finished(Summary {
                        removed_messages: summary.removed_messages,
                        updated_files: summary.updated_files,
                        preserved_unknown_lines: summary.preserved_unknown_lines,
                        failed_files: summary.failed_files,
                        cancelled: summary.cancelled,
                    })));
                }
                Ok(Some(CleanupEvent::Failed(cause))) | Err(cause) => {
                    emit(Output::Diagnostic {
                        operation: "history cleanup",
                        cause,
                    });
                    self.stop(&mut *emit);
                    emit(Output::Event(Event::Failed(Error::Cleanup)));
                }
            }
        }
    }

    fn maybe_start(
        &mut self,
        archive: &dyn CleanupHistory,
        room: ActiveRoom<'_>,
        now: Instant,
        emit: &mut impl FnMut(Output),
    ) {
        if !self.enabled() || self.job.is_some() {
            return;
        }
        let active = match room {
            ActiveRoom::Closed => None,
            ActiveRoom::Opening => return,
            ActiveRoom::Open(room_id) => Some(room_id),
        };
        self.release_deferred(active, now);
        if now < self.next_run {
            return;
        }
        let rooms = self.retry_rooms.take();
        if let Some(active) = active
            && rooms
                .as_ref()
                .is_none_or(|rooms| rooms.iter().any(|room| room == active))
        {
            self.deferred_room = Some(active.to_owned());
        }
        self.next_run = now + DAILY;
        match archive.clean_history(self.period, rooms, active.map(str::to_owned)) {
            Ok(job) => self.job = Some(job),
            Err(cause) => {
                emit(Output::Diagnostic {
                    operation: "history cleanup",
                    cause,
                });
                emit(Output::Event(Event::Failed(Error::Cleanup)));
            }
        }
    }

    fn enabled(&self) -> bool {
        self.available && self.period != RetentionPeriod::Forever
    }

    fn release_deferred(&mut self, active: Option<&str>, now: Instant) {
        if self.deferred_room.as_deref() == active {
            return;
        }
        let Some(room_id) = self.deferred_room.take() else {
            return;
        };
        if self.next_run > now || self.retry_rooms.is_some() {
            let rooms = self.retry_rooms.get_or_insert_with(Vec::new);
            if !rooms.contains(&room_id) {
                rooms.push(room_id);
            }
        }
        self.next_run = now;
    }
}
