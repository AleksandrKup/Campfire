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
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

const PACKET_TIME: Duration = Duration::from_millis(5);
const SAMPLES: usize = 480;
const PACKET_BYTES: usize = SAMPLES * 2;
const MAX_CAPTURE_STREAMS: usize = 32;

pub(crate) struct PreparedSource(Option<WindowTarget>);

struct WindowTarget {
    process: u32,
    lifetime: OwnedFd,
}

impl WindowTarget {
    fn open(identifier: &str) -> Result<Self> {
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
}

impl CaptureSource {
    pub(crate) fn prepare(self) -> Result<PreparedSource> {
        Ok(PreparedSource(match self {
            Self::AllApplications => None,
            Self::Window(identifier) => Some(WindowTarget::open(&identifier)?),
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
    Ok(pulse_list::<SinkInput>("sink-inputs", stop)?
        .into_iter()
        .filter_map(|stream| {
            let process = stream
                .properties
                .get("application.process.id")?
                .parse()
                .ok()?;
            let binary = stream
                .properties
                .get("application.process.binary")
                .map(String::as_str);
            if process == std::process::id()
                || binary.is_some_and(|name| name.eq_ignore_ascii_case("campfire"))
                || source
                    .0
                    .as_ref()
                    .is_some_and(|window| window.process != process)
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
        .collect())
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
            let _ = sender.try_send(Bytes::from(packet));
        }
        std::thread::sleep(PACKET_TIME.saturating_sub(cycle.elapsed()));
    }
    Ok(())
}
