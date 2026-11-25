use crate::storage::DataPaths;
use std::{
    io::{self, Write},
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

const MAX_EVENTS: usize = 120_000;
static TRACE: OnceLock<Trace> = OnceLock::new();

struct Trace {
    started: Instant,
    next_renderer: AtomicU64,
    events: Mutex<Vec<RenderEvent>>,
    dropped_events: AtomicU64,
}

struct RenderEvent {
    elapsed_us: u128,
    renderer: u64,
    width: u32,
    height: u32,
}

#[derive(Default)]
pub(super) struct RendererTiming {
    last_frame_id: u64,
    ordinal: Option<u64>,
}

pub(crate) struct Recording(PathBuf);

pub(crate) fn start(paths: &DataPaths, started: Instant) -> io::Result<Option<Recording>> {
    if std::env::var("CAMPFIRE_TEST_VIDEO_RENDER_TIMING").as_deref() != Ok("1") {
        return Ok(None);
    }
    let directory = paths.settings.join("Diagnostics");
    std::fs::create_dir_all(&directory)?;
    TRACE
        .set(Trace::new(started))
        .map_err(|_| io::Error::other("Video render timing was already initialized"))?;
    Ok(Some(Recording(directory.join("video-render-timing.csv"))))
}

impl RendererTiming {
    pub(super) fn record_draw(&mut self, frame_id: u64, width: u32, height: u32) {
        if let Some(trace) = TRACE.get() {
            self.record_draw_in(trace, frame_id, width, height);
        }
    }

    fn record_draw_in(&mut self, trace: &Trace, frame_id: u64, width: u32, height: u32) {
        if frame_id <= self.last_frame_id {
            return;
        }
        self.last_frame_id = frame_id;
        let renderer = *self
            .ordinal
            .get_or_insert_with(|| trace.next_renderer.fetch_add(1, Ordering::Relaxed));
        trace.record(RenderEvent {
            elapsed_us: trace.started.elapsed().as_micros(),
            renderer,
            width,
            height,
        });
    }
}

impl Trace {
    fn new(started: Instant) -> Self {
        Self {
            started,
            next_renderer: AtomicU64::new(1),
            events: Mutex::new(Vec::with_capacity(MAX_EVENTS)),
            dropped_events: AtomicU64::new(0),
        }
    }

    fn record(&self, event: RenderEvent) {
        if let Ok(mut events) = self.events.try_lock()
            && events.len() < MAX_EVENTS
        {
            events.push(event);
            return;
        }
        self.dropped_events.fetch_add(1, Ordering::Relaxed);
    }

    fn write(&self, mut output: impl Write) -> io::Result<()> {
        let events = self
            .events
            .lock()
            .map_err(|_| io::Error::other("Video render trace lock poisoned"))?;
        writeln!(
            output,
            "# dropped_render_events={}",
            self.dropped_events.load(Ordering::Relaxed)
        )?;
        writeln!(output, "elapsed_us,renderer,width,height")?;
        for event in &*events {
            writeln!(
                output,
                "{},{},{},{}",
                event.elapsed_us, event.renderer, event.width, event.height
            )?;
        }
        output.flush()
    }
}

impl Recording {
    pub(crate) fn finish(self) -> io::Result<()> {
        TRACE
            .get()
            .expect("Recording initializes the trace")
            .write(io::BufWriter::new(std::fs::File::create(self.0)?))
    }
}

#[test]
fn counts_new_frame_draws_per_renderer_and_reports_skipped_samples() {
    let trace = Trace::new(Instant::now());
    let mut tile = RendererTiming::default();
    let mut separate_window = RendererTiming::default();
    tile.record_draw_in(&trace, 10, 3840, 2160);
    tile.record_draw_in(&trace, 10, 3840, 2160);
    tile.record_draw_in(&trace, 9, 3840, 2160);
    separate_window.record_draw_in(&trace, 10, 3840, 2160);
    {
        let _busy = trace.events.lock().unwrap();
        tile.record_draw_in(&trace, 11, 3840, 2160);
    }
    tile.record_draw_in(&trace, 11, 3840, 2160);
    tile.record_draw_in(&trace, 12, 1920, 1080);

    let mut output = Vec::new();
    trace.write(&mut output).unwrap();
    let csv = String::from_utf8(output).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("# dropped_render_events=1"));
    assert_eq!(lines.next(), Some("elapsed_us,renderer,width,height"));
    let recorded: Vec<_> = lines
        .map(|line| {
            let (elapsed_us, data) = line.split_once(',').unwrap();
            (elapsed_us.parse::<u128>().unwrap(), data)
        })
        .collect();
    assert_eq!(recorded.len(), 3);
    assert!(recorded.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    assert_eq!(
        recorded
            .into_iter()
            .map(|(_, data)| data)
            .collect::<Vec<_>>(),
        ["1,3840,2160", "2,3840,2160", "1,1920,1080"]
    );
}
