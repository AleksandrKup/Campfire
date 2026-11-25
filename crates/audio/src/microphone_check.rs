use crate::Audio;
use anyhow::Result;
use bytes::Bytes;
use campfire_application::voice::{
    AudioOutput,
    settings::{
        CaptureEffects, InputProcessing, MAX_MICROPHONE_GAIN_PERCENT, Preferences, VoiceActivation,
    },
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

enum CheckEvent {
    Ready,
    Finished(Result<(), String>),
}

#[derive(Default)]
struct CheckLevels {
    peak: AtomicU32,
    gain_percent: AtomicU32,
    voice_activation: AtomicU32,
    capture_effects: AtomicU8,
    clipped: AtomicBool,
    echo: AtomicBool,
    #[cfg(feature = "test-support")]
    received_packets: std::sync::atomic::AtomicUsize,
}

impl CheckLevels {
    fn apply(&self, audio: &Audio) {
        audio.set_echo_cancellation(self.echo.load(Ordering::Relaxed));
        audio.microphone_gain(self.gain_percent.load(Ordering::Relaxed) as u16);
        audio.set_voice_activation(VoiceActivation::decode(
            self.voice_activation.load(Ordering::Relaxed),
        ));
        audio.set_capture_effects(CaptureEffects::decode(
            self.capture_effects.load(Ordering::Relaxed),
        ));
    }
}

/// Owns a local monitor worker. It has no room handle or network sender.
/// The worker enforces its deadline even while a native dialog blocks the UI.
pub struct MicrophoneCheck {
    stop: mpsc::Sender<()>,
    events: mpsc::Receiver<CheckEvent>,
    worker: Option<JoinHandle<()>>,
    levels: Arc<CheckLevels>,
    input_device: String,
    output_device: String,
    ready: bool,
}

impl MicrophoneCheck {
    pub fn start(
        input_device: &str,
        output_device: &str,
        gain_percent: u16,
        activation: VoiceActivation,
        effects: CaptureEffects,
    ) -> Self {
        Self::start_monitor(
            input_device,
            output_device,
            25,
            Duration::from_secs(30),
            InputProcessing {
                gain_percent,
                activation,
                effects,
                echo_cancellation: false,
            },
        )
    }

    pub fn from_preferences(preferences: &Preferences) -> Self {
        Self::start_monitor(
            &preferences.input_device,
            &preferences.output_device,
            25,
            Duration::from_secs(30),
            preferences.effective_processing(),
        )
    }

    fn start_monitor(
        input_device: &str,
        output_device: &str,
        volume_percent: u16,
        maximum_duration: Duration,
        processing: InputProcessing,
    ) -> Self {
        let (stop, stopping) = mpsc::channel();
        let (events, receiving) = mpsc::channel();
        let levels = Arc::new(CheckLevels {
            gain_percent: AtomicU32::new(u32::from(
                processing.gain_percent.min(MAX_MICROPHONE_GAIN_PERCENT),
            )),
            voice_activation: AtomicU32::new(processing.activation.encode()),
            capture_effects: AtomicU8::new(processing.effects.encode()),
            echo: AtomicBool::new(processing.echo_cancellation),
            ..Default::default()
        });
        let worker_levels = levels.clone();
        let input = input_device.to_owned();
        let output = output_device.to_owned();
        let worker = std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let mut audio = Audio::open(&output)?;
                // A cancelled startup must not subsequently open a microphone.
                if !matches!(stopping.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    return Ok(());
                }
                let (sender, packets) = mpsc::sync_channel::<Bytes>(8);
                worker_levels.apply(&audio);
                audio.microphone(move |packet| sender.try_send(packet).is_ok(), &input, true)?;
                audio.allow_transmission(true);
                let started = Instant::now();
                let _ = events.send(CheckEvent::Ready);
                loop {
                    if started.elapsed() >= maximum_duration
                        || !matches!(
                            stopping.recv_timeout(Duration::from_millis(10)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        )
                    {
                        break;
                    }
                    if let Some(error) = audio.take_error() {
                        anyhow::bail!(error);
                    }
                    worker_levels.apply(&audio);
                    if audio.take_input_clip() {
                        worker_levels.clipped.store(true, Ordering::Relaxed);
                    }
                    while let Ok(packet) = packets.try_recv() {
                        audio.receive_with_volume(
                            "__local_microphone_check".into(),
                            &packet,
                            volume_percent,
                        );
                        #[cfg(feature = "test-support")]
                        worker_levels
                            .received_packets
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    worker_levels
                        .peak
                        .store(audio.input_level().to_bits(), Ordering::Relaxed);
                }
                Ok(())
            })();
            // The audio streams have been dropped before completion is reported.
            worker_levels.peak.store(0, Ordering::Relaxed);
            let _ = events.send(CheckEvent::Finished(
                result.map_err(|error| format!("{error:#}")),
            ));
        });
        Self {
            stop,
            events: receiving,
            worker: Some(worker),
            levels,
            input_device: input_device.into(),
            output_device: output_device.into(),
            ready: false,
        }
    }

    pub fn uses_devices(&self, input_device: &str, output_device: &str) -> bool {
        self.input_device == input_device && self.output_device == output_device
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.levels.peak.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }
    pub fn set_processing(&self, processing: InputProcessing) {
        self.set_gain(processing.gain_percent);
        self.set_voice_activation(processing.activation);
        self.set_capture_effects(processing.effects);
        self.levels
            .echo
            .store(processing.echo_cancellation, Ordering::Relaxed);
    }

    pub fn set_gain(&self, percent: u16) {
        self.levels.gain_percent.store(
            u32::from(percent.min(MAX_MICROPHONE_GAIN_PERCENT)),
            Ordering::Relaxed,
        );
    }
    pub fn set_voice_activation(&self, activation: VoiceActivation) {
        self.levels
            .voice_activation
            .store(activation.encode(), Ordering::Relaxed);
    }
    pub fn set_capture_effects(&self, effects: CaptureEffects) {
        self.levels
            .capture_effects
            .store(effects.encode(), Ordering::Relaxed);
    }
    pub fn take_clipped(&self) -> bool {
        self.levels.clipped.swap(false, Ordering::Relaxed)
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn poll(&mut self) -> Result<bool> {
        loop {
            match self.events.try_recv() {
                Ok(CheckEvent::Ready) => self.ready = true,
                Ok(CheckEvent::Finished(result)) => {
                    result.map_err(anyhow::Error::msg)?;
                    return Ok(false);
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(true),
                Err(mpsc::TryRecvError::Disconnected) => {
                    anyhow::bail!("Проверка микрофона завершилась неожиданно")
                }
            }
        }
    }
}

impl Drop for MicrophoneCheck {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    use super::*;

    pub fn real_microphone_check_captures_and_releases_without_network() -> Result<()> {
        anyhow::ensure!(
            std::env::var("CAMPFIRE_TEST_MICROPHONE").as_deref() == Ok("1"),
            "Set CAMPFIRE_TEST_MICROPHONE=1 to explicitly enable microphone capture"
        );
        let mut check = MicrophoneCheck::start_monitor(
            "",
            "",
            0,
            Duration::from_millis(500),
            InputProcessing {
                gain_percent: 100,
                activation: Default::default(),
                effects: Default::default(),
                echo_cancellation: false,
            },
        );
        let levels = check.levels.clone();
        let started = Instant::now();
        while levels.received_packets.load(Ordering::Relaxed) < 3
            && started.elapsed() < Duration::from_secs(3)
        {
            anyhow::ensure!(check.poll()?, "Microphone worker finished before capture");
            std::thread::sleep(Duration::from_millis(10));
        }
        let captured = levels.received_packets.load(Ordering::Relaxed);
        // Simulate a blocked UI: the worker must close its streams itself.
        std::thread::sleep(Duration::from_millis(600));
        anyhow::ensure!(
            !check.poll()?,
            "Deadline did not stop the monitor independently of UI"
        );
        drop(check);
        anyhow::ensure!(captured >= 3, "No microphone packets received");
        anyhow::ensure!(
            levels.peak.load(Ordering::Relaxed) == 0,
            "Monitor did not stop"
        );
        let mut check = MicrophoneCheck::start_monitor(
            "",
            "",
            0,
            Duration::from_secs(30),
            InputProcessing {
                gain_percent: 100,
                activation: Default::default(),
                effects: Default::default(),
                echo_cancellation: false,
            },
        );
        let levels = check.levels.clone();
        let started = Instant::now();
        while !check.ready() && started.elapsed() < Duration::from_secs(3) {
            anyhow::ensure!(check.poll()?, "Monitor stopped during startup");
            std::thread::sleep(Duration::from_millis(10));
        }
        anyhow::ensure!(check.ready(), "Monitor did not become ready");
        drop(check);
        anyhow::ensure!(
            levels.peak.load(Ordering::Relaxed) == 0,
            "Explicit stop did not join worker"
        );
        Ok(())
    }
}
