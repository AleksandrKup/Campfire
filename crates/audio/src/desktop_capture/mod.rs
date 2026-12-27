//! System playback capture for outgoing screen shares.
#[cfg(windows)]
use anyhow::Result;
use bytes::Bytes;
use campfire_application::capture_catalog::ScreenSource as Source;
use campfire_application::screen_share::ScreenAudioSelection;
#[cfg(windows)]
mod source;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod source;
pub use source::PreparedSource;
#[cfg(target_os = "linux")]
use source::run;
#[cfg(target_os = "linux")]
pub use source::{AudioApplication, DesktopScreenAudioCatalog, ScanApplications};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum CaptureSource {
    AllApplications,
    Window(String),
}

fn resolve_source(
    selection: ScreenAudioSelection,
    video: &Source,
    window: Option<&str>,
) -> anyhow::Result<CaptureSource> {
    Ok(match selection {
        ScreenAudioSelection::FollowVideo => match video {
            Source::Window(identifier) => CaptureSource::Window(identifier.clone()),
            _ => CaptureSource::AllApplications,
        },
        ScreenAudioSelection::AllApplications => CaptureSource::AllApplications,
        ScreenAudioSelection::OtherWindow => CaptureSource::Window(
            window
                .filter(|window| !window.is_empty())
                .ok_or_else(|| anyhow::anyhow!("Выбери окно приложения для передачи звука"))?
                .to_owned(),
        ),
    })
}

/// Verify the selected window or process before any loopback capture starts.
pub fn prepare_source(
    selection: ScreenAudioSelection,
    video: &Source,
    window: Option<&str>,
) -> anyhow::Result<PreparedSource> {
    resolve_source(selection, video, window)?.prepare()
}

/// Local queue metadata. The receiver still sees the original CFA2 datagram.
#[derive(Debug)]
pub struct CapturedAudio {
    audience: u64,
    stopped: Arc<AtomicBool>,
    bytes: Bytes,
}

impl CapturedAudio {
    pub fn into_current(self, audience: Option<u64>) -> Option<Bytes> {
        (audience == Some(self.audience) && !self.stopped.load(Ordering::Acquire))
            .then_some(self.bytes)
    }

    #[cfg(feature = "test-support")]
    pub fn fixture(audience: u64, stopped: bool, bytes: Bytes) -> Self {
        Self {
            audience,
            stopped: Arc::new(AtomicBool::new(stopped)),
            bytes,
        }
    }
}

struct PacketOutput {
    sender: tokio::sync::mpsc::Sender<CapturedAudio>,
    audience: u64,
    stopped: Arc<AtomicBool>,
}

pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    errors: mpsc::Receiver<String>,
    dropped_packets: Arc<AtomicU64>,
}
impl Capture {
    pub fn start(
        source: PreparedSource,
        sender: tokio::sync::mpsc::Sender<CapturedAudio>,
        audience: impl Fn() -> Option<u64> + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (error_sender, errors) = mpsc::channel();
        let dropped_packets = Arc::new(AtomicU64::new(0));
        let capture_drops = dropped_packets.clone();
        let thread = std::thread::spawn(move || {
            let source = Arc::new(source);
            let result = capture_audiences(
                || flag.load(Ordering::Relaxed) || sender.is_closed(),
                audience,
                |epoch, resuming, active| {
                    run(
                        source.clone(),
                        PacketOutput {
                            sender: sender.clone(),
                            audience: epoch,
                            stopped: flag.clone(),
                        },
                        active,
                        capture_drops.clone(),
                        resuming,
                    )
                },
            );
            if let Err(error) = result {
                eprintln!("screen audio: {error:#}");
                let _ = error_sender.send(format!("Звук демонстрации недоступен: {error:#}"));
            }
        });
        Self {
            stop,
            thread: Some(thread),
            errors,
            dropped_packets,
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

fn capture_audiences(
    stopped: impl Fn() -> bool,
    audience: impl Fn() -> Option<u64>,
    mut capture: impl FnMut(u64, bool, &dyn Fn() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut resuming = false;
    while !stopped() {
        let Some(epoch) = audience() else {
            std::thread::park_timeout(std::time::Duration::from_millis(40));
            continue;
        };
        let active = || !stopped() && audience() == Some(epoch);
        // A new audience starts a fresh device session. A late device error
        // from the previous session must not disable its replacement.
        let result = capture(epoch, resuming, &active);
        if active() {
            return result;
        }
        resuming = true;
    }
    Ok(())
}

fn submit_packet(output: &PacketOutput, packet: Vec<u8>, dropped: &AtomicU64) -> bool {
    use tokio::sync::mpsc::error::TrySendError;
    match output.sender.try_send(CapturedAudio {
        audience: output.audience,
        stopped: output.stopped.clone(),
        bytes: Bytes::from(packet),
    }) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            dropped.fetch_add(1, Ordering::Relaxed);
            true
        }
        Err(TrySendError::Closed(_)) => false,
    }
}

#[cfg(windows)]
fn run(
    source: Arc<PreparedSource>,
    output: PacketOutput,
    active: &dyn Fn() -> bool,
    dropped_packets: Arc<AtomicU64>,
    _resuming: bool,
) -> Result<()> {
    use std::collections::VecDeque;

    let (process_id, include) = source.target()?;
    wasapi::initialize_mta().ok()?;
    struct ComApartment;
    impl Drop for ComApartment {
        fn drop(&mut self) {
            wasapi::deinitialize();
        }
    }
    let _com_apartment = ComApartment;
    // Exclude Campfire from whole-desktop loopback, so friends' voices are not echoed back.
    let mut client = wasapi::AudioClient::new_application_loopback_client(process_id, include)?;
    let format = wasapi::WaveFormat::new(32, 32, wasapi::SampleType::Float, 48_000, 2, None);
    client.initialize_client(
        &format,
        wasapi::Direction::Capture,
        wasapi::StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: 0,
        },
        None,
    )?;
    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    let mut queue = VecDeque::new();
    let session = rand::random::<u64>();
    let mut sequence = 0u64;
    client.start_stream()?;
    let result = (|| -> Result<()> {
        while active() {
            while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
                capture.read_from_device_to_deque(&mut queue)?;
            }
            while queue.len() >= 240 * 2 * 4 && active() {
                let mut packet = Vec::with_capacity(980);
                packet.extend_from_slice(b"CFA2");
                packet.extend_from_slice(&session.to_be_bytes());
                packet.extend_from_slice(&sequence.to_be_bytes());
                for _ in 0..480 {
                    let raw = [
                        queue.pop_front().unwrap(),
                        queue.pop_front().unwrap(),
                        queue.pop_front().unwrap(),
                        queue.pop_front().unwrap(),
                    ];
                    let sample = f32::from_le_bytes(raw).clamp(-1.0, 1.0);
                    packet.extend_from_slice(&((sample * 32767.0) as i16).to_le_bytes());
                }
                sequence += 1;
                if !active() || !submit_packet(&output, packet, &dropped_packets) {
                    return Ok(());
                }
            }
            let _ = event.wait_for_event(20);
        }
        Ok(())
    })();
    let _ = client.stop_stream();
    result
}

#[cfg(test)]
#[test]
fn a_late_capture_error_does_not_disable_the_returning_viewer() {
    let audience = std::cell::Cell::new(Some(7));
    let mut attempts = Vec::new();
    let result = capture_audiences(
        || false,
        || audience.get(),
        |epoch, resuming, active| {
            attempts.push((epoch, resuming));
            assert!(active());
            if epoch == 7 {
                audience.set(None);
                assert!(!active());
                audience.set(Some(8));
                assert!(!active());
                anyhow::bail!("expired capture");
            }
            assert_eq!(attempts.len(), 2);
            anyhow::bail!("current capture");
        },
    );
    assert_eq!(attempts, [(7, false), (8, true)]);
    assert_eq!(result.unwrap_err().to_string(), "current capture");
}

#[cfg(test)]
#[test]
fn queued_audio_expires_when_its_capture_ends_even_when_the_audience_stays() {
    let (sender, mut inbox) = tokio::sync::mpsc::channel(2);
    let stopped = Arc::new(AtomicBool::new(false));
    let output = PacketOutput {
        sender,
        audience: 7,
        stopped: stopped.clone(),
    };
    let drops = AtomicU64::default();
    assert!(submit_packet(&output, vec![1], &drops));
    assert!(submit_packet(&output, vec![2], &drops));
    assert_eq!(
        inbox
            .try_recv()
            .unwrap()
            .into_current(Some(7))
            .unwrap()
            .as_ref(),
        &[1]
    );
    stopped.store(true, Ordering::Release);
    assert!(inbox.try_recv().unwrap().into_current(Some(7)).is_none());
    assert_eq!(drops.load(Ordering::Relaxed), 0);
}

#[cfg(all(feature = "test-support", windows))]
mod fixture_cases {
    use super::*;
    pub fn closed_application_window_fails_before_starting_any_loopback_capture() {
        let result = CaptureSource::Window("window:0".into()).prepare();
        assert!(format!("{:#}", result.err().unwrap()).contains("Окно приложения закрыто"));
    }

    pub fn system_audio_capture_starts_and_stops_without_microphone() {
        let (sender, _receiver) = tokio::sync::mpsc::channel(16);
        let capture = Capture::start(
            CaptureSource::AllApplications.prepare().unwrap(),
            sender,
            || Some(1),
        );
        std::thread::sleep(std::time::Duration::from_millis(750));
        assert!(
            capture.errors.try_recv().is_err(),
            "Could not start process loopback"
        );
        let started = std::time::Instant::now();
        drop(capture);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}

impl campfire_application::screen_share::CaptureStatus for Capture {
    fn take_capture_error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    #[cfg(windows)]
    pub use super::fixture_cases::*;
    pub use super::source::fixture_cases::*;
}

impl campfire_application::screen_share::AudioCaptureStatus for Capture {
    fn dropped_packets(&self) -> u64 {
        self.dropped_packets.load(Ordering::Relaxed)
    }
}
