use super::CaptureSource;
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fd::OwnedFd,
    fs::{OFlags, fcntl_setfl},
    process::{Pid, PidfdFlags, pidfd_open},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Read},
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

const PACKET_TIME: Duration = Duration::from_millis(5);
const SAMPLES: usize = 480;
const PACKET_BYTES: usize = SAMPLES * 2;
const MAX_CAPTURE_STREAMS: usize = 32;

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
    output: ChildStdout,
    buffer: [u8; PACKET_BYTES],
    filled: usize,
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
            output,
            buffer: [0; PACKET_BYTES],
            filled: 0,
        })
    }

    fn mix(&mut self, mixed: &mut [i32; SAMPLES]) -> Result<bool> {
        while self.filled < PACKET_BYTES {
            match self.output.read(&mut self.buffer[self.filled..]) {
                Ok(0) => return Ok(false),
                Ok(bytes) => self.filled += bytes,
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(true),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        for (sample, bytes) in mixed.iter_mut().zip(self.buffer.as_chunks::<2>().0) {
            *sample += i32::from(i16::from_le_bytes(*bytes));
        }
        self.filled = 0;
        Ok(true)
    }
}

pub(super) fn run(
    source: PreparedSource,
    sender: tokio::sync::mpsc::Sender<Bytes>,
    stop: Arc<AtomicBool>,
    dropped_packets: Arc<AtomicU64>,
) -> Result<()> {
    let session = rand::random::<u64>();
    let mut sequence = 0u64;
    let mut monitors = BTreeMap::<Stream, Monitor>::new();
    let mut refresh = Instant::now();
    while !stop.load(Ordering::Relaxed) && !sender.is_closed() {
        let cycle = Instant::now();
        if cycle >= refresh {
            let selected = match streams(&source, &stop) {
                Err(_) if stop.load(Ordering::Relaxed) => break,
                result => result?,
            };
            monitors.retain(|stream, _| selected.contains(stream));
            for stream in selected {
                if let std::collections::btree_map::Entry::Vacant(slot) = monitors.entry(stream) {
                    let monitor = Monitor::start(slot.key())?;
                    slot.insert(monitor);
                }
            }
            refresh = Instant::now() + Duration::from_millis(600);
        }
        let mut samples = [0; SAMPLES];
        monitors.retain(|_, monitor| monitor.mix(&mut samples).unwrap_or(false));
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
            if !super::submit_packet(&sender, packet, &dropped_packets) {
                break;
            }
        }
        std::thread::sleep(PACKET_TIME.saturating_sub(cycle.elapsed()));
    }
    Ok(())
}

#[cfg(feature = "test-support")]
pub(super) mod fixture_cases {
    use super::*;
    use campfire_application::devices::ScreenAudioApplication;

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
