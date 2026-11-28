use crate::localization::tr;
use crate::media::screen::Source;
#[cfg(windows)]
use anyhow::Result;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
#[cfg(windows)]
mod source;
#[cfg(target_os = "linux")]
#[path = "desktop_audio/linux.rs"]
mod source;
pub(crate) use source::PreparedSource;
#[cfg(target_os = "linux")]
use source::run;
#[cfg(target_os = "linux")]
pub(crate) use source::{AudioApplication, audio_applications};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SourceSelection {
    #[default]
    FollowVideo,
    AllApplications,
    OtherWindow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CaptureSource {
    AllApplications,
    Window(String),
}

impl SourceSelection {
    pub(crate) const ALL: [Self; 3] = [Self::FollowVideo, Self::AllApplications, Self::OtherWindow];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::FollowVideo => tr!(audio_from_the_selected_screen_or_window),
            Self::AllApplications => tr!(all_apps_except_campfire),
            Self::OtherWindow => tr!(audio_from_another_app),
        }
    }

    pub(crate) fn resolve(
        self,
        video: &Source,
        window: Option<&str>,
    ) -> anyhow::Result<CaptureSource> {
        Ok(match self {
            Self::FollowVideo => match video {
                Source::Window(identifier) => CaptureSource::Window(identifier.clone()),
                _ => CaptureSource::AllApplications,
            },
            Self::AllApplications => CaptureSource::AllApplications,
            Self::OtherWindow => CaptureSource::Window(
                window
                    .filter(|window| !window.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Выбери окно приложения для передачи звука"))?
                    .to_owned(),
            ),
        })
    }
}

pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub errors: mpsc::Receiver<String>,
    pub(crate) dropped_packets: Arc<AtomicU64>,
}
impl Capture {
    pub fn start(source: PreparedSource, sender: tokio::sync::mpsc::Sender<Bytes>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (error_sender, errors) = mpsc::channel();
        let dropped_packets = Arc::new(AtomicU64::new(0));
        let capture_drops = dropped_packets.clone();
        let thread = std::thread::spawn(move || {
            if let Err(error) = run(source, sender, flag, capture_drops) {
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
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn submit_packet(
    sender: &tokio::sync::mpsc::Sender<Bytes>,
    packet: Vec<u8>,
    dropped: &AtomicU64,
) -> bool {
    use tokio::sync::mpsc::error::TrySendError;
    match sender.try_send(Bytes::from(packet)) {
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
    source: PreparedSource,
    sender: tokio::sync::mpsc::Sender<Bytes>,
    stop: Arc<AtomicBool>,
    dropped_packets: Arc<AtomicU64>,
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
        while !stop.load(Ordering::Relaxed) {
            while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
                capture.read_from_device_to_deque(&mut queue)?;
            }
            while queue.len() >= 240 * 2 * 4 {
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
                if !submit_packet(&sender, packet, &dropped_packets) {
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn closed_application_window_fails_before_starting_any_loopback_capture() {
        let result = CaptureSource::Window("window:0".into()).prepare();
        assert!(format!("{:#}", result.err().unwrap()).contains("Окно приложения закрыто"));
    }

    #[test]
    #[ignore = "Requires Windows process loopback audio support"]
    fn system_audio_capture_starts_and_stops_without_microphone() {
        let (sender, _receiver) = tokio::sync::mpsc::channel(16);
        let capture = Capture::start(CaptureSource::AllApplications.prepare().unwrap(), sender);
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
