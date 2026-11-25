use campfire_application::history::{
    CleanupHistory, CleanupJob, HistoryError, RetentionSettings,
    retention::{
        ActiveRoom, CleanupEvent, CleanupSummary, Controller, Event, Output, RetentionPeriod,
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

struct Policy;

impl RetentionSettings for Policy {
    fn load_period(&self) -> Result<RetentionPeriod, HistoryError> {
        Ok(RetentionPeriod::SevenDays)
    }

    fn save_period(&self, _period: RetentionPeriod) -> Result<(), HistoryError> {
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Selection {
    rooms: Option<Vec<String>>,
    excluded: Option<String>,
}

struct Archive {
    requests: Mutex<Vec<Selection>>,
    results: Mutex<Vec<CleanupEvent>>,
}

struct Job(RefCell<VecDeque<CleanupEvent>>);

impl CleanupJob for Job {
    fn poll(&self) -> Result<Option<CleanupEvent>, HistoryError> {
        Ok(self.0.borrow_mut().pop_front())
    }

    fn stop_and_drain(self: Box<Self>) -> Vec<CleanupEvent> {
        self.0.into_inner().into()
    }
}

impl CleanupHistory for Archive {
    fn clean_history(
        &self,
        period: RetentionPeriod,
        rooms: Option<Vec<String>>,
        excluded_room: Option<String>,
    ) -> Result<Box<dyn CleanupJob>, HistoryError> {
        assert_eq!(period, RetentionPeriod::SevenDays);
        self.requests.lock().unwrap().push(Selection {
            rooms,
            excluded: excluded_room,
        });
        let results = std::mem::take(&mut *self.results.lock().unwrap());
        Ok(Box::new(Job(RefCell::new(results.into()))))
    }
}

fn collect(events: &mut Vec<Event>) -> impl FnMut(Output) + '_ {
    move |output| match output {
        Output::Event(event) => events.push(event),
        Output::Diagnostic { operation, cause } => panic!("{operation}: {cause:#}"),
    }
}

#[test]
fn cleanup_retries_busy_rooms_and_releases_the_deferred_room_when_it_closes() {
    let archive = Archive {
        requests: Mutex::default(),
        results: Mutex::new(vec![CleanupEvent::Finished(CleanupSummary {
            busy_rooms: vec!["busy".into()],
            ..CleanupSummary::default()
        })]),
    };
    let now = Instant::now();
    let mut events = Vec::new();
    let mut controller = Controller::load(Box::new(Policy), now, collect(&mut events));
    controller.poll(&archive, ActiveRoom::Opening, || now, collect(&mut events));
    assert!(archive.requests.lock().unwrap().is_empty());
    controller.poll(
        &archive,
        ActiveRoom::Open("active"),
        || now,
        collect(&mut events),
    );
    assert!(controller.status().cleaning);
    controller.poll(
        &archive,
        ActiveRoom::Open("active"),
        || now,
        collect(&mut events),
    );
    assert!(controller.status().retrying);
    let later = now + Duration::from_secs(29);
    controller.poll(
        &archive,
        ActiveRoom::Open("active"),
        || later,
        collect(&mut events),
    );
    assert_eq!(archive.requests.lock().unwrap().len(), 1);
    controller.poll(&archive, ActiveRoom::Closed, || later, collect(&mut events));
    assert_eq!(
        *archive.requests.lock().unwrap(),
        [
            Selection {
                rooms: None,
                excluded: Some("active".into())
            },
            Selection {
                rooms: Some(vec!["busy".into(), "active".into()]),
                excluded: None
            },
        ],
    );
}

#[test]
fn opening_a_room_drains_already_committed_cleanup_events() {
    let archive = Archive {
        requests: Mutex::default(),
        results: Mutex::new(vec![CleanupEvent::Pruned {
            room_id: "previous".into(),
        }]),
    };
    let now = Instant::now();
    let mut events = Vec::new();
    let mut controller = Controller::load(Box::new(Policy), now, collect(&mut events));
    controller.poll(&archive, ActiveRoom::Closed, || now, collect(&mut events));
    controller.before_open(now, collect(&mut events));
    assert!(!controller.status().cleaning);
    assert!(events.contains(&Event::ArchiveChanged {
        room_id: "previous".into()
    }));
    controller.poll(&archive, ActiveRoom::Opening, || now, collect(&mut events));
    assert_eq!(archive.requests.lock().unwrap().len(), 1);
}

#[test]
fn a_slow_event_consumer_does_not_shorten_the_cleanup_retry_delay() {
    let archive = Archive {
        requests: Mutex::default(),
        results: Mutex::new(vec![
            CleanupEvent::Pruned {
                room_id: "other".into(),
            },
            CleanupEvent::Finished(CleanupSummary {
                busy_rooms: vec!["busy".into()],
                ..CleanupSummary::default()
            }),
        ]),
    };
    let started = Instant::now();
    let now = Cell::new(started);
    let mut events = Vec::new();
    let mut controller = Controller::load(Box::new(Policy), started, collect(&mut events));
    controller.poll(
        &archive,
        ActiveRoom::Closed,
        || now.get(),
        collect(&mut events),
    );
    controller.poll(
        &archive,
        ActiveRoom::Closed,
        || now.get(),
        |output| {
            if matches!(output, Output::Event(Event::ArchiveChanged { .. })) {
                now.set(started + Duration::from_secs(40));
            }
            collect(&mut events)(output);
        },
    );
    assert_eq!(archive.requests.lock().unwrap().len(), 1);
    now.set(started + Duration::from_secs(70));
    controller.poll(
        &archive,
        ActiveRoom::Closed,
        || now.get(),
        collect(&mut events),
    );
    assert_eq!(archive.requests.lock().unwrap().len(), 2);
}
