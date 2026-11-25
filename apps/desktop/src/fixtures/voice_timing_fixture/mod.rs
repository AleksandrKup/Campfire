//! Opt-in voice metadata for the isolated Windows playback probe.
#[cfg(windows)]
use crate::storage::DataPaths;
use campfire_audio::voice_codec::VoiceHeader;
#[cfg(windows)]
use std::path::PathBuf;
use std::{
    collections::HashMap,
    io::{self, Write},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

pub(crate) mod transport;

const MAX_EVENTS: usize = 200_000;
static TRACE: OnceLock<Trace> = OnceLock::new();

struct Trace {
    started: Instant,
    active: AtomicBool,
    events: Mutex<Vec<Event>>,
    dropped: AtomicU64,
    next_route: AtomicU64,
    transport: Option<transport::TransportTrace>,
}

#[derive(Clone, Copy)]
struct Event {
    elapsed_us: u128,
    session: u64,
    sequence: u64,
    stage: &'static str,
    route: Option<TraceRoute>,
}

#[cfg(windows)]
pub(crate) struct Recording(PathBuf);

#[derive(Clone, Copy)]
pub(crate) struct TraceRoute(u64);

#[cfg(windows)]
pub(crate) fn start(paths: &DataPaths, started: Instant) -> io::Result<Option<Recording>> {
    if std::env::var("CAMPFIRE_TEST_VOICE_TIMING").as_deref() != Ok("1") {
        return Ok(None);
    }
    let directory = paths.settings.join("Diagnostics");
    std::fs::create_dir_all(&directory)?;
    TRACE
        .set(Trace {
            started,
            active: AtomicBool::new(true),
            events: Mutex::new(Vec::with_capacity(MAX_EVENTS)),
            dropped: AtomicU64::new(0),
            next_route: AtomicU64::new(1),
            transport: (std::env::var("CAMPFIRE_TEST_VOICE_TRANSPORT").as_deref() == Ok("1"))
                .then(transport::TransportTrace::default),
        })
        .map_err(|_| io::Error::other("Voice timing was already initialized"))?;
    campfire_audio::test_support::set_voice_trace(record);
    Ok(Some(Recording(directory.join("voice-packet-timing.csv"))))
}

fn active_trace() -> Option<&'static Trace> {
    TRACE
        .get()
        .filter(|trace| trace.active.load(Ordering::Relaxed))
}

pub(crate) fn allocate_route() -> Option<TraceRoute> {
    active_trace().map(|trace| TraceRoute(trace.next_route.fetch_add(1, Ordering::Relaxed)))
}

pub(crate) fn record(header: VoiceHeader, stage: &'static str) {
    if let Some(trace) = active_trace() {
        trace.record(header, stage, None);
    }
}

pub(crate) fn record_route(header: VoiceHeader, stage: &'static str, route: TraceRoute) {
    if let Some(trace) = active_trace() {
        trace.record(header, stage, Some(route));
    }
}

impl Trace {
    fn record(&self, header: VoiceHeader, stage: &'static str, route: Option<TraceRoute>) {
        let event = Event {
            elapsed_us: self.started.elapsed().as_micros(),
            session: header.session,
            sequence: header.sequence,
            stage,
            route,
        };
        // Never block the device callback or the network task for diagnostics.
        if let Ok(mut events) = self.events.try_lock()
            && events.len() < MAX_EVENTS
        {
            events.push(event);
            return;
        }
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

fn write_events(mut writer: impl Write, events: &[Event], dropped: u64) -> io::Result<()> {
    writeln!(writer, "# dropped_trace_events={dropped}")?;
    writeln!(writer, "elapsed_us,stream,sequence,stage,route")?;
    let mut streams = HashMap::new();
    for event in events {
        let next = streams.len() + 1;
        let stream = streams.entry(event.session).or_insert(next);
        write!(
            writer,
            "{},{stream},{},{},",
            event.elapsed_us, event.sequence, event.stage
        )?;
        if let Some(route) = event.route {
            write!(writer, "{}", route.0)?;
        }
        writeln!(writer)?;
    }
    Ok(())
}

#[cfg(windows)]
impl Recording {
    pub(crate) fn finish(self) -> io::Result<()> {
        let trace = TRACE.get().expect("Recording initializes the trace");
        trace.active.store(false, Ordering::Relaxed);
        let events = trace
            .events
            .lock()
            .map_err(|_| io::Error::other("Voice trace lock poisoned"))?;
        let mut output = io::BufWriter::new(std::fs::File::create(&self.0)?);
        write_events(&mut output, &events, trace.dropped.load(Ordering::Relaxed))?;
        output.flush()?;
        if let Some(transport) = &trace.transport {
            transport.finish(&self.0.with_file_name("voice-transport-timing.csv"))?;
        }
        Ok(())
    }
}

#[test]
fn timing_export_replaces_session_ids_and_reports_incomplete_traces() {
    let events = [
        Event {
            elapsed_us: 10,
            session: 98_765_432,
            sequence: 7,
            stage: "network",
            route: None,
        },
        Event {
            elapsed_us: 20,
            session: 98_765_432,
            sequence: 7,
            stage: "dequeued",
            route: None,
        },
        Event {
            elapsed_us: 24,
            session: 98_765_432,
            sequence: 7,
            stage: "send_ok",
            route: Some(TraceRoute(1)),
        },
        Event {
            elapsed_us: 25,
            session: 98_765_432,
            sequence: 7,
            stage: "send_error",
            route: Some(TraceRoute(2)),
        },
        Event {
            elapsed_us: 30,
            session: 12_345_678,
            sequence: 2,
            stage: "played",
            route: None,
        },
        Event {
            elapsed_us: 35,
            session: 98_765_432,
            sequence: 8,
            stage: "send_ok",
            route: Some(TraceRoute(1)),
        },
    ];
    let mut output = Vec::new();
    write_events(&mut output, &events, 3).unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "# dropped_trace_events=3\nelapsed_us,stream,sequence,stage,route\n10,1,7,network,\n20,1,7,dequeued,\n24,1,7,send_ok,1\n25,1,7,send_error,2\n30,2,2,played,\n35,1,8,send_ok,1\n"
    );
}

#[test]
fn busy_or_full_trace_does_not_block_audio_and_reports_its_own_losses() {
    let trace = Trace {
        started: Instant::now(),
        active: AtomicBool::new(true),
        events: Mutex::new(Vec::with_capacity(MAX_EVENTS)),
        dropped: AtomicU64::new(0),
        next_route: AtomicU64::new(1),
        transport: None,
    };
    let header = VoiceHeader {
        session: 42,
        sequence: 7,
    };
    let busy = trace.events.lock().unwrap();
    trace.record(header, "network", None);
    assert_eq!(trace.dropped.load(Ordering::Relaxed), 1);
    drop(busy);
    trace.record(header, "network", None);
    let mut events = trace.events.lock().unwrap();
    let event = events[0];
    events.resize(MAX_EVENTS, event);
    drop(events);
    trace.record(header, "played", None);
    assert_eq!(trace.events.lock().unwrap().len(), MAX_EVENTS);
    assert_eq!(trace.dropped.load(Ordering::Relaxed), 2);
}
