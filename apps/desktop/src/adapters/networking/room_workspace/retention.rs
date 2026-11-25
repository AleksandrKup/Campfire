//! Own the retention policy and coordinate the worker with live room timelines.

use super::{Controller as RoomController, DesktopRoomWorkspace, EVENTS_PER_TICK, Intent};
use crate::history::{CleanupEvent, CleanupSummary};
use campfire_application::{
    history::{
        CleanupJob, RetentionSettings,
        retention::{Error, Event, Request, RetentionPeriod, Status, Summary, Workspace},
    },
    room::RoomEvent,
    session::QueueUnavailable,
};
use std::time::{Duration, Instant};

const DAILY: Duration = Duration::from_secs(86_400);
const RETRY: Duration = Duration::from_secs(30);

pub(super) struct Controller {
    policy: Box<dyn RetentionSettings + Send>,
    period: RetentionPeriod,
    available: bool,
    job: Option<Box<dyn CleanupJob<Event = CleanupEvent>>>,
    next_run: Instant,
    retry_rooms: Option<Vec<String>>,
    deferred_room: Option<String>,
}

impl Controller {
    pub(super) fn load(policy: Box<dyn RetentionSettings + Send>) -> Self {
        let (period, available) = match policy.load_period() {
            Ok(period) => (period, true),
            Err(error) => {
                eprintln!("history retention settings: {error:#}");
                (RetentionPeriod::Forever, false)
            }
        };
        Self {
            policy,
            period,
            available,
            job: None,
            next_run: Instant::now(),
            retry_rooms: None,
            deferred_room: None,
        }
    }

    fn status(&self) -> Status {
        Status {
            period: self.period,
            available: self.available,
            cleaning: self.job.is_some(),
            retrying: self.retry_rooms.is_some() || self.deferred_room.is_some(),
        }
    }

    fn enabled(&self) -> bool {
        self.available && self.period != RetentionPeriod::Forever
    }

    fn inactive_room(&mut self, active: Option<&str>, now: Instant) {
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

impl Workspace for DesktopRoomWorkspace {
    fn submit_retention(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        self.queue(Intent::Retention(request))
    }
}

impl RoomController {
    pub(super) fn publish_retention(&self) {
        self.retention_event(Event::Status(self.retention.status()));
    }

    fn retention_event(&self, event: Event) {
        self.output.send(RoomEvent::HistoryRetention(event));
    }

    pub(super) fn apply_retention(&mut self, request: Request) {
        let result = if !self.retention.available {
            Err(Error::Disabled)
        } else {
            match request {
                Request::SetPeriod(period) => self.change_retention_period(period),
                Request::RunNow if !self.retention.enabled() => Err(Error::Disabled),
                Request::RunNow if self.retention.job.is_some() => Err(Error::Busy),
                Request::RunNow => {
                    self.retention.next_run = Instant::now();
                    self.retention.retry_rooms = None;
                    Ok(())
                }
            }
        };
        self.publish_retention();
        self.retention_event(Event::Requested(result));
    }

    fn change_retention_period(&mut self, period: RetentionPeriod) -> Result<(), Error> {
        self.stop_retention();
        let retention = &mut self.retention;
        retention.next_run = Instant::now();
        retention.retry_rooms = None;
        retention.deferred_room = None;
        match retention.policy.save_period(period) {
            Ok(()) => {
                retention.period = period;
                Ok(())
            }
            Err(error) => {
                eprintln!("history retention policy save: {error:#}");
                retention.period = RetentionPeriod::Forever;
                Err(Error::SavePolicy)
            }
        }
    }

    /// Finish any in-flight replacement before the room actor can load offsets
    /// from the archive. Subsequent jobs skip that open room.
    pub(super) fn prepare_retention_room_transition(&mut self) {
        if self.retention.job.is_some() {
            self.stop_retention();
            self.retention.next_run = Instant::now();
            self.retention.retry_rooms = None;
            self.publish_retention();
        }
    }

    pub(super) fn stop_retention(&mut self) {
        if let Some(job) = self.retention.job.take() {
            for event in job.stop_and_drain() {
                if let CleanupEvent::Pruned { room_id } = event {
                    self.retention_event(Event::ArchiveChanged { room_id });
                }
            }
        }
    }

    pub(super) fn poll_retention(&mut self) {
        let before = self.retention.status();
        self.poll_retention_events();
        self.maybe_start_retention();
        if before != self.retention.status() {
            self.publish_retention();
        }
    }

    fn poll_retention_events(&mut self) {
        for _ in 0..EVENTS_PER_TICK {
            let Some(job) = self.retention.job.as_ref() else {
                break;
            };
            match job.poll() {
                Ok(None) => break,
                Ok(Some(CleanupEvent::Pruned { room_id })) => {
                    self.retention_event(Event::ArchiveChanged { room_id });
                }
                Ok(Some(CleanupEvent::Finished(summary))) => {
                    self.stop_retention();
                    self.finish_retention(summary);
                }
                Ok(Some(CleanupEvent::Failed(error))) => {
                    eprintln!("history cleanup: {error}");
                    self.stop_retention();
                    self.retention_event(Event::Failed(Error::Cleanup));
                }
                Err(error) => {
                    eprintln!("history cleanup: {error:#}");
                    self.stop_retention();
                    self.retention_event(Event::Failed(Error::Cleanup));
                }
            }
        }
    }

    fn finish_retention(&mut self, summary: CleanupSummary) {
        if !summary.busy_rooms.is_empty() {
            self.retention.retry_rooms = Some(summary.busy_rooms);
            self.retention.next_run = Instant::now() + RETRY;
        }
        self.retention_event(Event::Finished(Summary {
            removed_messages: summary.removed_messages,
            updated_files: summary.updated_files,
            preserved_unknown_lines: summary.preserved_unknown_lines,
            failed_files: summary.failed_files,
            cancelled: summary.cancelled,
        }));
    }

    fn maybe_start_retention(&mut self) {
        if !self.retention.enabled() || self.retention.job.is_some() {
            return;
        }
        let active = match &self.room {
            Some(session) => {
                let Some(room) = &session.room else { return };
                Some(room.id.as_str())
            }
            None => None,
        };
        let now = Instant::now();
        self.retention.inactive_room(active, now);
        if now < self.retention.next_run {
            return;
        }
        let rooms = self.retention.retry_rooms.take();
        if let Some(active) = active
            && rooms
                .as_ref()
                .is_none_or(|rooms| rooms.iter().any(|room| room == active))
        {
            self.retention.deferred_room = Some(active.to_owned());
        }
        self.retention.next_run = now + DAILY;
        match self
            .history
            .clean_history(self.retention.period, rooms, active.map(str::to_owned))
        {
            Ok(job) => self.retention.job = Some(job),
            Err(error) => {
                eprintln!("history cleanup: {error:#}");
                self.retention_event(Event::Failed(Error::Cleanup));
            }
        }
    }
}
