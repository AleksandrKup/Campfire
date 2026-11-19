use anyhow::Result;
use bytes::Bytes;
mod source;
pub(crate) use source::{CaptureSource, SourceSelection};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub errors: mpsc::Receiver<String>,
}
impl Capture {
    pub fn start(source: CaptureSource, sender: tokio::sync::mpsc::Sender<Bytes>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (error_sender, errors) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            if let Err(error) = run(source, sender, flag) {
                eprintln!("screen audio: {error:#}");
                let _ = error_sender.send(
                    "Звук демонстрации недоступен. Проверь аудиоустройство и версию Windows".into(),
                );
            }
        });
        Self {
            stop,
            thread: Some(thread),
            errors,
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

fn run(
    source: CaptureSource,
    sender: tokio::sync::mpsc::Sender<Bytes>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    wasapi::initialize_mta().ok()?;
    struct ComApartment;
    impl Drop for ComApartment {
        fn drop(&mut self) {
            wasapi::deinitialize();
        }
    }
    let _com_apartment = ComApartment;
    let (process_id, include) = match source {
        CaptureSource::Window(id) => {
            let handle = id.strip_prefix("window:").unwrap_or(&id).parse::<usize>()?;
            let mut process_id = 0;
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                    windows::Win32::Foundation::HWND(handle as *mut _),
                    Some(&mut process_id),
                );
            }
            anyhow::ensure!(process_id != 0, "Окно закрыто");
            anyhow::ensure!(
                process_id != std::process::id(),
                "Звук Campfire не передаётся"
            );
            (process_id, true)
        }
        _ => (std::process::id(), false),
    };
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
                let _ = sender.try_send(Bytes::from(packet));
            }
            let _ = event.wait_for_event(20);
        }
        Ok(())
    })();
    let _ = client.stop_stream();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_application_window_fails_before_starting_any_loopback_capture() {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(16);
        let error = run(
            CaptureSource::Window("window:0".into()),
            sender,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap_err();
        assert!(error.to_string().contains("Окно закрыто"));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    #[ignore = "Requires Windows process loopback audio support"]
    fn system_audio_capture_starts_and_stops_without_microphone() {
        let (sender, _receiver) = tokio::sync::mpsc::channel(16);
        let capture = Capture::start(CaptureSource::AllApplications, sender);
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
