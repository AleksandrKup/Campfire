use super::CaptureSource;
use super::PacketOutput;
use anyhow::{Context, Result, ensure};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fd::OwnedFd,
    fs::{OFlags, fcntl_setfl},
    process::{Pid, PidfdFlags, pidfd_open},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::File,
    io::{ErrorKind, Read},
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

const PACKET_TIME: Duration = Duration::from_millis(5);
const SAMPLES: usize = 480;
const PACKET_BYTES: usize = SAMPLES * 2;
const MAX_CAPTURE_STREAMS: usize = 32;
const MAX_BACKLOG_PACKETS: usize = 8;
const MAX_READ_BYTES: usize = 256 * 1024;
const CATALOG_REFRESH: Duration = Duration::from_millis(600);
const CATALOG_FAILURE_GRACE: Duration = Duration::from_secs(5);

pub struct PreparedSource(Option<ProcessTarget>);

struct ProcessTarget {
    process: u32,
    lifetime: OwnedFd,
}

impl ProcessTarget {
    fn for_window(identifier: &str) -> Result<Self> {
        let window: u32 = identifier
            .strip_prefix("x11:")
            .context("Нужно окно X11")?
            .parse()?;
        let (connection, _) = x11rb::connect(None)?;
        let property = connection.intern_atom(true, b"_NET_WM_PID")?.reply()?.atom;
        ensure!(
            property != u32::from(AtomEnum::NONE),
            "У окна нет идентификатора процесса"
        );
        let reply = connection
            .get_property(false, window, property, AtomEnum::CARDINAL, 0, 1)?
            .reply()?;
        let process = reply
            .value32()
            .and_then(|mut values| values.next())
            .context("У окна нет идентификатора процесса")?;
        Self::open(process)
    }

    fn open(process: u32) -> Result<Self> {
        ensure!(process != std::process::id(), "Звук Campfire не передаётся");
        let pid =
            Pid::from_raw(i32::try_from(process)?).context("Неверный идентификатор процесса")?;
        let lifetime = pidfd_open(pid, PidfdFlags::empty())?;
        Ok(Self { process, lifetime })
    }

    fn verify(&self) -> Result<()> {
        let now = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        ensure!(
            poll(
                &mut [PollFd::new(&self.lifetime, PollFlags::IN)],
                Some(&now)
            )? == 0,
            "Выбранное приложение закрылось"
        );
        Ok(())
    }

    fn includes(&self, process: u32) -> bool {
        is_in_process_tree(process, self.process)
    }
}

fn is_in_process_tree(mut process: u32, root: u32) -> bool {
    for _ in 0..32 {
        if process == root {
            return true;
        }
        if process <= 1 {
            break;
        }
        let Ok(status) = std::fs::read_to_string(format!("/proc/{process}/status")) else {
            break;
        };
        let Some(parent) = status
            .lines()
            .find_map(|line| line.strip_prefix("PPid:"))
            .and_then(|parent| parent.trim().parse().ok())
        else {
            break;
        };
        process = parent;
    }
    false
}

impl CaptureSource {
    pub(super) fn prepare(self) -> Result<PreparedSource> {
        Ok(PreparedSource(match self {
            Self::AllApplications => None,
            Self::Window(identifier) => Some(ProcessTarget::for_window(&identifier)?),
        }))
    }
}

struct ChildProcess(Child);

impl Drop for ChildProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl ChildProcess {
    fn start(program: &str, arguments: &[&str]) -> Result<(Self, ChildStdout)> {
        let mut process = Self(
            Command::new(program)
                .args(arguments)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .with_context(|| format!("Не удалось запустить {program}"))?,
        );
        let output = process.0.stdout.take().context("Нет аудиоканала")?;
        fcntl_setfl(&output, OFlags::NONBLOCK)?;
        Ok((process, output))
    }
}

fn pulse_list<T: for<'de> Deserialize<'de>>(object: &str, stop: &AtomicBool) -> Result<Vec<T>> {
    let (mut process, mut output) =
        ChildProcess::start("pactl", &["--format=json", "list", object])?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let interval = Timespec {
        tv_sec: 0,
        tv_nsec: 20_000_000,
    };
    let mut buffer = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        ensure!(
            !stop.load(Ordering::Relaxed) && Instant::now() < deadline,
            "Нет ответа от звукового сервера"
        );
        match output.read(&mut chunk) {
            Ok(0) => {
                if let Some(status) = process.0.try_wait()? {
                    ensure!(status.success(), "Звуковой сервер недоступен");
                    return Ok(serde_json::from_slice(&buffer)?);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(length) => {
                buffer.extend_from_slice(&chunk[..length]);
                ensure!(
                    buffer.len() <= 4 * 1024 * 1024,
                    "Слишком много звуковых устройств"
                );
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                poll(&mut [PollFd::new(&output, PollFlags::IN)], Some(&interval))?;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
}

#[derive(Deserialize)]
struct Sink {
    index: u32,
    name: String,
    monitor_source_name: Option<String>,
}

#[derive(Deserialize)]
struct SinkInput {
    index: u32,
    sink: u32,
    properties: BTreeMap<String, String>,
}

impl SinkInput {
    fn process(&self) -> Option<u32> {
        let process = self
            .properties
            .get("application.process.id")?
            .parse()
            .ok()?;
        let binary = self.properties.get("application.process.binary");
        (process != 0
            && process != std::process::id()
            && !binary.is_some_and(|name| name.eq_ignore_ascii_case("campfire")))
        .then_some(process)
    }
}

pub struct AudioApplication {
    name: Option<String>,
    target: ProcessTarget,
}

impl campfire_application::devices::ScreenAudioApplication for AudioApplication {
    type Preparation = PreparedSource;
    type Error = anyhow::Error;

    fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    fn process_id(&self) -> u32 {
        self.target.process
    }

    fn prepare(&self) -> Result<PreparedSource> {
        self.target.verify()?;
        Ok(PreparedSource(Some(ProcessTarget {
            process: self.target.process,
            lifetime: self.target.lifetime.try_clone()?,
        })))
    }
}

pub struct DesktopScreenAudioCatalog;

pub struct ScanApplications(std::sync::mpsc::Receiver<Result<Vec<AudioApplication>>>);

impl campfire_application::devices::ScreenAudioCatalog for DesktopScreenAudioCatalog {
    type Application = AudioApplication;
    type Error = anyhow::Error;
    type Scan = ScanApplications;

    fn scan(&self, wake: impl FnOnce() + Send + 'static) -> Result<Self::Scan> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new().spawn(move || {
            let _ = sender.send(audio_applications());
            wake();
        })?;
        Ok(ScanApplications(receiver))
    }
}

impl campfire_application::capture_catalog::CaptureJob for ScanApplications {
    type Output = Vec<AudioApplication>;
    type Error = anyhow::Error;

    fn poll(&self) -> Result<Option<Self::Output>> {
        match self.0.try_recv() {
            Ok(result) => result.map(Some),
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err(std::sync::mpsc::RecvError.into())
            }
        }
    }
}

fn audio_applications() -> Result<Vec<AudioApplication>> {
    let inputs = pulse_list::<SinkInput>("sink-inputs", &AtomicBool::new(false))?;
    Ok(applications_from_inputs(inputs))
}

fn applications_from_inputs(inputs: Vec<SinkInput>) -> Vec<AudioApplication> {
    let mut seen = BTreeSet::new();
    let mut applications: Vec<_> = inputs
        .into_iter()
        .filter_map(|input| {
            let process = input.process()?;
            if !seen.insert(process) {
                return None;
            }
            let name = input
                .properties
                .get("application.name")
                .or_else(|| input.properties.get("application.process.binary"))
                .map(|name| {
                    name.chars()
                        .filter(|character| !character.is_control())
                        .take(100)
                        .collect::<String>()
                })
                .filter(|name| !name.trim().is_empty());
            Some(AudioApplication {
                name,
                target: ProcessTarget::open(process).ok()?,
            })
        })
        .take(MAX_CAPTURE_STREAMS)
        .collect();
    applications.sort_by(|left, right| {
        left.name
            .is_none()
            .cmp(&right.name.is_none())
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.target.process.cmp(&right.target.process))
    });
    applications
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Stream {
    index: u32,
    process: u32,
    monitor: String,
}

fn streams(source: &PreparedSource, stop: &AtomicBool) -> Result<BTreeSet<Stream>> {
    if let Some(target) = &source.0 {
        target.verify()?;
    }
    let sinks: BTreeMap<_, _> = pulse_list::<Sink>("sinks", stop)?
        .into_iter()
        .map(|sink| {
            (
                sink.index,
                sink.monitor_source_name
                    .unwrap_or_else(|| format!("{}.monitor", sink.name)),
            )
        })
        .collect();
    let inputs = pulse_list::<SinkInput>("sink-inputs", stop)?;
    if let Some(target) = &source.0 {
        target.verify()?;
    }
    let selected = inputs
        .into_iter()
        .filter_map(|stream| {
            let process = stream.process()?;
            if source
                .0
                .as_ref()
                .is_some_and(|target| !target.includes(process))
            {
                return None;
            }
            Some(Stream {
                index: stream.index,
                process,
                monitor: sinks.get(&stream.sink)?.clone(),
            })
        })
        .take(MAX_CAPTURE_STREAMS)
        .collect();
    if let Some(target) = &source.0 {
        target.verify()?;
    }
    Ok(selected)
}

struct Monitor {
    _process: ChildProcess,
    output: File,
    pcm: PcmBuffer,
}

struct PcmBuffer {
    packets: VecDeque<[u8; PACKET_BYTES]>,
    buffer: [u8; PACKET_BYTES],
    filled: usize,
}

impl Default for PcmBuffer {
    fn default() -> Self {
        Self {
            packets: VecDeque::new(),
            buffer: [0; PACKET_BYTES],
            filled: 0,
        }
    }
}

impl PcmBuffer {
    fn push(&mut self, mut bytes: &[u8], dropped: &AtomicU64) {
        while !bytes.is_empty() {
            let count = bytes.len().min(PACKET_BYTES - self.filled);
            self.buffer[self.filled..self.filled + count].copy_from_slice(&bytes[..count]);
            self.filled += count;
            bytes = &bytes[count..];
            if self.filled == PACKET_BYTES {
                if self.packets.len() == MAX_BACKLOG_PACKETS {
                    self.packets.pop_front();
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
                self.packets.push_back(self.buffer);
                self.filled = 0;
            }
        }
    }

    fn mix(&mut self, mixed: &mut [i32; SAMPLES]) {
        if let Some(packet) = self.packets.pop_front() {
            for (sample, bytes) in mixed.iter_mut().zip(packet.as_chunks::<2>().0) {
                *sample += i32::from(i16::from_le_bytes(*bytes));
            }
        }
    }
}

impl Monitor {
    fn start(stream: &Stream) -> Result<Self> {
        let (process, output) = ChildProcess::start(
            "parec",
            &[
                "--raw",
                "--format=s16le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=20",
                &format!("--device={}", stream.monitor),
                &format!("--monitor-stream={}", stream.index),
            ],
        )?;
        Ok(Self {
            _process: process,
            output: File::from(OwnedFd::from(output)),
            pcm: PcmBuffer::default(),
        })
    }

    fn mix(&mut self, mixed: &mut [i32; SAMPLES], dropped: &AtomicU64) -> Result<bool> {
        // Drain available PCM independently of the output timer. A late wakeup
        // must not strand stale audio in the child pipe indefinitely.
        let mut bytes = [0; 4096];
        let mut read = 0;
        while read < MAX_READ_BYTES {
            match self.output.read(&mut bytes) {
                Ok(0) => return Ok(false),
                Ok(length) => {
                    read += length;
                    self.pcm.push(&bytes[..length], dropped);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.pcm.mix(mixed);
        Ok(true)
    }
}

/// Discovery never runs on the PCM delivery thread. Only the latest complete
/// snapshot is retained, and shutdown cancels a running pactl query as well.
struct StreamCatalog {
    latest: Arc<Mutex<Option<Result<BTreeSet<Stream>>>>>,
    retry_first_scan: bool,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl StreamCatalog {
    fn start(
        stop: Arc<AtomicBool>,
        refresh: Duration,
        resuming: bool,
        mut scan: impl FnMut(&AtomicBool) -> Result<BTreeSet<Stream>> + Send + 'static,
    ) -> Result<Self> {
        let latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
        let stopped = stop.clone();
        let thread = std::thread::Builder::new()
            .name("screen-audio-catalog".into())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    let result = scan(&stopped);
                    if stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    *output.lock().unwrap_or_else(|error| error.into_inner()) = Some(result);
                    std::thread::park_timeout(refresh);
                }
            })?;
        Ok(Self {
            latest,
            retry_first_scan: resuming,
            stop,
            thread: Some(thread),
        })
    }

    fn take(&mut self) -> Option<Result<BTreeSet<Stream>>> {
        let result = self.latest.try_lock().ok()?.take()?;
        // A resumed capture has no live monitors yet. Allow exactly one
        // transient failure and let the next scheduled scan decide.
        if std::mem::take(&mut self.retry_first_scan) && result.is_err() {
            return None;
        }
        Some(result)
    }
}

impl Drop for StreamCatalog {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

pub(super) fn run(
    source: Arc<PreparedSource>,
    output: PacketOutput,
    active: &dyn Fn() -> bool,
    dropped_packets: Arc<AtomicU64>,
    resuming: bool,
) -> Result<()> {
    // Stopping this catalog must not stop the outer worker waiting for new viewers.
    let catalog = StreamCatalog::start(
        Arc::new(AtomicBool::new(false)),
        CATALOG_REFRESH,
        resuming,
        move |stop| streams(&source, stop),
    )?;
    run_capture(output, active, dropped_packets, catalog, Monitor::start)
}

fn run_capture(
    output: PacketOutput,
    active: &dyn Fn() -> bool,
    dropped_packets: Arc<AtomicU64>,
    mut catalog: StreamCatalog,
    mut open_monitor: impl FnMut(&Stream) -> Result<Monitor>,
) -> Result<()> {
    let session = rand::random::<u64>();
    let mut sequence = 0u64;
    let mut monitors = BTreeMap::<Stream, Monitor>::new();
    let mut last_catalog_success = None;
    let mut next_packet = Instant::now();
    while active() && !output.sender.is_closed() {
        if let Some(result) = catalog.take() {
            let selected = match result {
                Err(_) if !active() => break,
                Ok(selected) => {
                    last_catalog_success = Some(Instant::now());
                    Some(selected)
                }
                // A failed catalog query does not invalidate already running
                // PCM monitors. Retry briefly before reporting a persistent
                // server/source failure; never keep stale selection forever.
                Err(_)
                    if !monitors.is_empty()
                        && last_catalog_success.is_some_and(|updated: Instant| {
                            updated.elapsed() < CATALOG_FAILURE_GRACE
                        }) =>
                {
                    None
                }
                Err(error) => return Err(error),
            };
            if let Some(selected) = selected {
                monitors.retain(|stream, _| selected.contains(stream));
                for stream in selected {
                    if let std::collections::btree_map::Entry::Vacant(slot) = monitors.entry(stream)
                    {
                        let monitor = open_monitor(slot.key())?;
                        slot.insert(monitor);
                    }
                }
            }
        }
        let mut samples = [0; SAMPLES];
        monitors.retain(|_, monitor| monitor.mix(&mut samples, &dropped_packets).unwrap_or(false));
        if !monitors.is_empty() {
            let mut packet = Vec::with_capacity(20 + PACKET_BYTES);
            packet.extend_from_slice(b"CFA2");
            packet.extend_from_slice(&session.to_be_bytes());
            packet.extend_from_slice(&sequence.to_be_bytes());
            for sample in samples {
                packet.extend_from_slice(
                    &(sample.clamp(i16::MIN.into(), i16::MAX.into()) as i16).to_le_bytes(),
                );
            }
            sequence = sequence.wrapping_add(1);
            if !active() || !super::submit_packet(&output, packet, &dropped_packets) {
                break;
            }
        }
        next_packet += PACKET_TIME;
        let now = Instant::now();
        // Catch up brief scheduler jitter without accumulating one sleep's
        // overshoot on every frame. A long stall resumes at bounded live PCM.
        if now.saturating_duration_since(next_packet) >= PACKET_TIME * MAX_BACKLOG_PACKETS as u32 {
            next_packet = now + PACKET_TIME;
        }
        std::thread::sleep(next_packet.saturating_duration_since(now));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn only_a_resumed_catalog_can_retry_its_first_failed_scan() {
    let failure = || Err(anyhow::anyhow!("transient catalog error"));
    for (resuming, recovered) in [(true, true), (true, false), (false, false)] {
        let latest = Arc::new(Mutex::new(None));
        let mut catalog = StreamCatalog {
            latest: latest.clone(),
            retry_first_scan: resuming,
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
        };
        assert!(catalog.take().is_none());
        *latest.lock().unwrap() = Some(failure());
        if !resuming {
            assert!(catalog.take().unwrap().is_err());
            continue;
        }
        assert!(catalog.take().is_none());
        *latest.lock().unwrap() = Some(if recovered {
            Ok(BTreeSet::new())
        } else {
            failure()
        });
        assert_eq!(catalog.take().unwrap().is_ok(), recovered);
    }
}

#[cfg(feature = "test-support")]
pub(super) mod fixture_cases {
    use super::*;
    use campfire_application::devices::ScreenAudioApplication;

    pub fn pcm_backlog_keeps_only_recent_complete_frames() {
        let mut pcm = PcmBuffer::default();
        let dropped = AtomicU64::new(0);
        for value in 0i16..100 {
            let bytes = [value.to_le_bytes(); SAMPLES].concat();
            // Partial pipe reads must preserve channel and frame alignment.
            pcm.push(&bytes[..317], &dropped);
            pcm.push(&bytes[317..], &dropped);
        }
        assert_eq!(pcm.packets.len(), MAX_BACKLOG_PACKETS);
        assert_eq!(pcm.filled, 0);
        assert_eq!(dropped.load(Ordering::Relaxed), 92);
        for value in 92..100 {
            let mut mixed = [0; SAMPLES];
            pcm.mix(&mut mixed);
            assert!(mixed.iter().all(|sample| *sample == value));
        }
        let mut mixed = [0; SAMPLES];
        pcm.mix(&mut mixed);
        assert_eq!(mixed, [0; SAMPLES]);
    }

    pub fn slow_catalog_refresh_does_not_pause_pcm_and_stops_cleanly() -> Result<()> {
        use std::{io::Write, os::unix::net::UnixStream};

        let stop = Arc::new(AtomicBool::new(false));
        let scan_blocked = Arc::new(AtomicBool::new(false));
        let waiting = scan_blocked.clone();
        let monitor_ready = Arc::new(AtomicBool::new(false));
        let ready = monitor_ready.clone();
        let mut scans = 0;
        let refresh = Duration::from_millis(20);
        let catalog = StreamCatalog::start(stop.clone(), refresh, false, move |stop| {
            scans += 1;
            if scans == 2 {
                while !ready.load(Ordering::Acquire) && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                anyhow::bail!("Synthetic transient catalog failure");
            }
            if scans > 2 {
                waiting.store(true, Ordering::Release);
                // Stand in for a slow pactl call. It stays blocked throughout
                // the assertion and must be cancelled by capture shutdown.
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            Ok(BTreeSet::from([Stream {
                index: 1,
                process: 1,
                monitor: "synthetic".into(),
            }]))
        })?;
        let (reader, mut writer) = UnixStream::pair()?;
        reader.set_nonblocking(true)?;
        writer.set_write_timeout(Some(Duration::from_millis(200)))?;
        let monitor_process = ChildProcess(Command::new("sleep").arg("30").spawn()?);
        let monitor_process_id = monitor_process.0.id();
        let mut prepared = Some(Monitor {
            _process: monitor_process,
            output: File::from(OwnedFd::from(reader)),
            pcm: PcmBuffer::default(),
        });
        let producing = stop.clone();
        let producer = std::thread::spawn(move || {
            let frame = [8_192i16.to_le_bytes(); SAMPLES].concat();
            let mut next = Instant::now();
            while !producing.load(Ordering::Relaxed) && writer.write_all(&frame).is_ok() {
                next += PACKET_TIME;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        });
        let (sender, mut received) = tokio::sync::mpsc::channel(16);
        let capturing = stop.clone();
        let capture = std::thread::spawn(move || {
            run_capture(
                PacketOutput {
                    sender,
                    audience: 17,
                    stopped: capturing.clone(),
                },
                &|| !capturing.load(Ordering::Relaxed),
                Arc::new(AtomicU64::new(0)),
                catalog,
                |_| {
                    monitor_ready.store(true, Ordering::Release);
                    prepared.take().context("Synthetic monitor opened twice")
                },
            )
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut audible_while_scanning = 0;
        let mut valid_packets = true;
        while Instant::now() < deadline && audible_while_scanning < 80 {
            if let Ok(captured) = received.try_recv() {
                let packet = captured.bytes;
                valid_packets &= captured.audience == 17;
                if !crate::screen_audio::ScreenAudioInput::is_packet(&packet) {
                    valid_packets = false;
                    break;
                }
                if scan_blocked.load(Ordering::Acquire)
                    && packet[20..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .all(|bytes| i16::from_le_bytes(*bytes) == 8_192)
                {
                    audible_while_scanning += 1;
                }
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let stopping = Instant::now();
        stop.store(true, Ordering::Relaxed);
        let capture_result = capture.join().expect("capture thread panicked");
        producer.join().expect("synthetic PCM producer panicked");
        capture_result?;
        assert!(valid_packets);
        assert_eq!(
            audible_while_scanning, 80,
            "PCM stalled behind a catalog scan"
        );
        assert!(stopping.elapsed() < Duration::from_secs(1));
        assert!(!std::path::Path::new(&format!("/proc/{monitor_process_id}")).exists());
        Ok(())
    }

    fn input(process: &str, binary: &str) -> SinkInput {
        SinkInput {
            index: 1,
            sink: 1,
            properties: BTreeMap::from([
                ("application.process.id".into(), process.into()),
                ("application.process.binary".into(), binary.into()),
                ("application.name".into(), "Test player\n".into()),
            ]),
        }
    }

    pub fn audio_picker_deduplicates_processes_and_rejects_closed_sources() -> Result<()> {
        let mut child = ChildProcess(Command::new("sleep").arg("30").spawn()?);
        let process = child.0.id().to_string();
        let applications = applications_from_inputs(vec![
            input(&std::process::id().to_string(), "test"),
            input(&process, "Campfire"),
            input("invalid", "test"),
            input(&process, "player"),
            input(&process, "player"),
        ]);
        assert_eq!(applications.len(), 1);
        assert_eq!(applications[0].name(), Some("Test player"));
        assert_eq!(applications[0].process_id(), child.0.id());
        let PreparedSource(prepared) = applications[0].prepare()?;
        let prepared = prepared.context("Expected one selected process")?;
        assert_eq!(prepared.process, child.0.id());
        assert!(is_in_process_tree(child.0.id(), std::process::id()));
        assert!(!is_in_process_tree(std::process::id(), child.0.id()));
        child.0.kill()?;
        child.0.wait()?;
        assert!(applications[0].prepare().is_err());
        assert!(prepared.verify().is_err());
        Ok(())
    }
}
