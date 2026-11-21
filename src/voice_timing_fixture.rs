//! Opt-in metadata only tracing for the isolated GUI test, absent from production.
use crate::{media::voice_codec::VoiceHeader, storage::DataPaths};
use std::{
    collections::HashMap,
    io::{self, Write},
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

const MAX_EVENTS: usize = 200_000;
static TRACE: OnceLock<Trace> = OnceLock::new();

struct Trace {
    started: Instant,
    active: AtomicBool,
    events: Mutex<Vec<Event>>,
    dropped: AtomicU64,
}

#[derive(Clone, Copy)]
struct Event {
    elapsed_us: u128,
    session: u64,
    sequence: u64,
    stage: &'static str,
}

pub(crate) struct Recording(PathBuf);

pub(crate) fn start(paths: &DataPaths) -> io::Result<Option<Recording>> {
    if std::env::var("CAMPFIRE_TEST_VOICE_TIMING").as_deref() != Ok("1") {
        return Ok(None);
    }
    let directory = paths.settings.join("Diagnostics");
    std::fs::create_dir_all(&directory)?;
    TRACE
        .set(Trace {
            started: Instant::now(),
            active: AtomicBool::new(true),
            events: Mutex::new(Vec::with_capacity(MAX_EVENTS)),
            dropped: AtomicU64::new(0),
        })
        .map_err(|_| io::Error::other("Voice timing was already initialized"))?;
    Ok(Some(Recording(directory.join("voice-packet-timing.csv"))))
}

pub(crate) fn record(header: VoiceHeader, stage: &'static str) {
    let Some(trace) = TRACE
        .get()
        .filter(|trace| trace.active.load(Ordering::Relaxed))
    else {
        return;
    };
    trace.record(header, stage);
}

impl Trace {
    fn record(&self, header: VoiceHeader, stage: &'static str) {
        let event = Event {
            elapsed_us: self.started.elapsed().as_micros(),
            session: header.session,
            sequence: header.sequence,
            stage,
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
    writeln!(writer, "elapsed_us,stream,sequence,stage")?;
    let mut streams = HashMap::new();
    for event in events {
        let next = streams.len() + 1;
        let stream = streams.entry(event.session).or_insert(next);
        writeln!(
            writer,
            "{},{stream},{},{}",
            event.elapsed_us, event.sequence, event.stage
        )?;
    }
    Ok(())
}

impl Recording {
    pub(crate) fn finish(self) -> io::Result<()> {
        let trace = TRACE.get().expect("Recording initializes the trace");
        trace.active.store(false, Ordering::Relaxed);
        let events = trace
            .events
            .lock()
            .map_err(|_| io::Error::other("Voice trace lock poisoned"))?;
        let mut output = io::BufWriter::new(std::fs::File::create(self.0)?);
        write_events(&mut output, &events, trace.dropped.load(Ordering::Relaxed))?;
        output.flush()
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
        },
        Event {
            elapsed_us: 20,
            session: 98_765_432,
            sequence: 7,
            stage: "receive",
        },
        Event {
            elapsed_us: 30,
            session: 12_345_678,
            sequence: 2,
            stage: "played",
        },
    ];
    let mut output = Vec::new();
    write_events(&mut output, &events, 3).unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "# dropped_trace_events=3\nelapsed_us,stream,sequence,stage\n10,1,7,network\n20,1,7,receive\n30,2,2,played\n"
    );
}

#[test]
fn busy_or_full_trace_does_not_block_audio_and_reports_its_own_losses() {
    let trace = Trace {
        started: Instant::now(),
        active: AtomicBool::new(true),
        events: Mutex::new(Vec::with_capacity(MAX_EVENTS)),
        dropped: AtomicU64::new(0),
    };
    let header = VoiceHeader {
        session: 42,
        sequence: 7,
    };
    let busy = trace.events.lock().unwrap();
    trace.record(header, "network");
    assert_eq!(trace.dropped.load(Ordering::Relaxed), 1);
    drop(busy);
    trace.record(header, "network");
    let mut events = trace.events.lock().unwrap();
    let event = events[0];
    events.resize(MAX_EVENTS, event);
    drop(events);
    trace.record(header, "played");
    assert_eq!(trace.events.lock().unwrap().len(), MAX_EVENTS);
    assert_eq!(trace.dropped.load(Ordering::Relaxed), 2);
}
