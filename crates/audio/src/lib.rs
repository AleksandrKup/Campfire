//! Audio infrastructure for native devices, capture processing and playback.

use anyhow::Result;
use bytes::Bytes;
use campfire_application::media_statistics::VoicePlayoutStatistics;
use campfire_application::voice::{
    AudioOutput, AudioPacketSender, InputActivity,
    settings::{CaptureEffects, InputProcessing, MAX_MICROPHONE_GAIN_PERCENT, VoiceActivation},
};
use cpal::{Stream, traits::StreamTrait};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
};

mod capture;
mod capture_processing;
pub mod desktop_capture;
mod device_recovery;
mod devices;
mod echo;
mod limiter;
pub mod microphone_check;
mod playback;
mod screen_audio;
pub mod sounds;
mod voice_activation;
mod voice_buffer;
pub mod voice_codec;
mod voice_inbox;
mod voice_output;
mod voice_resampler;
pub mod voice_wire;

use devices::PreparedOutput;
pub use devices::devices;
use playback::{Mixer, MixerControl};
pub use screen_audio::ScreenAudioInput;

#[cfg(feature = "test-support")]
mod audio_tests;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    pub use super::audio_tests::*;
    pub use super::capture::test_support::*;
    pub use super::capture_processing::strength_tests as noise_strength;
    pub use super::capture_processing::test_support as capture_processing;
    pub use super::device_recovery::test_support as device_recovery;
    pub use super::limiter::test_support as limiter;
    pub use super::voice_activation::test_support as voice_activation;
    pub use super::voice_buffer::test_support as voice_buffer;
    pub use super::voice_inbox::test_support as voice_inbox;
    pub use super::voice_output::test_support as voice_output;
    pub use super::voice_resampler::test_support as voice_resampler;
    pub use campfire_rnnoise::test_support as rnnoise;

    pub fn set_voice_trace(callback: super::VoiceTrace) {
        let _ = super::VOICE_TRACE.set(callback);
    }

    pub fn has_voice_playback(audio: &super::Audio, peer: &str, session: u64, volume: u16) -> bool {
        audio
            .mixer
            .lock()
            .unwrap()
            .get(peer)
            .is_some_and(|channel| {
                channel.session == Some(session)
                    && channel.voice_playback.is_some()
                    && (channel.gain - f32::from(volume) / 100.0).abs() < 0.001
            })
    }

    pub fn screen_audio_playhead(audio: &super::Audio, peer: &str) -> Option<u64> {
        audio
            .mixer
            .lock()
            .unwrap()
            .get(&format!("screen:{peer}"))?
            .screen_playback
            .as_ref()?
            .buffer
            .played_through()
    }

    pub fn is_input_muted(audio: &super::Audio) -> bool {
        audio.muted.load(super::Ordering::Relaxed)
    }

    pub fn failed_output_reopens_same_device_preserving_mixer_and_screen_subscription()
    -> anyhow::Result<()> {
        use super::{Audio, AudioOutput, Ordering};
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };
        let mut audio = Audio::open("")?;
        let mixer = audio.mixer.clone();
        let control = audio.playback_control.clone();
        let screen = audio.watch_screen_audio("friend", 0.75).upgrade().unwrap();
        audio.voice_volume("friend", 175);
        audio.set_deafened(true);
        let old_health = audio.output.health.clone();
        old_health.fail();
        assert!(audio.take_error().is_some());
        assert!(audio.take_error().is_none());
        // Simulate an unplugged headset and a second microphone disappearing
        // after another output has opened. No input device is opened here.
        let previous_enabled = audio.output.enabled.clone();
        let mut pending = audio.prepare_device_change(Some(""))?;
        let staged = pending.output.as_ref().unwrap().1.enabled.clone();
        assert!(!staged.load(Ordering::Acquire));
        assert!(
            pending
                .prepare_input(|_| true, "invalid-device-id")
                .is_err()
        );
        drop(pending);
        assert!(!staged.load(Ordering::Acquire));
        assert!(Arc::ptr_eq(&old_health, &audio.output.health));
        assert!(Arc::ptr_eq(&previous_enabled, &audio.output.enabled));
        assert!(audio.output_device_id.is_empty());
        assert!(Arc::ptr_eq(
            &screen,
            &audio.screen_inputs.lock().unwrap()["friend"]
        ));
        audio
            .output_recovery
            .due(true, Instant::now() - Duration::from_secs(1));
        audio.recover_devices(|_| false, "", false);
        assert!(!Arc::ptr_eq(&old_health, &audio.output.health));
        assert!(!audio.output.health.failed());
        assert!(audio.output.enabled.load(Ordering::Relaxed));
        assert!(audio.output_device_id.is_empty());
        assert!(Arc::ptr_eq(&mixer, &audio.mixer));
        assert!(Arc::ptr_eq(&control, &audio.playback_control));
        assert!(Arc::ptr_eq(
            &screen,
            &audio.screen_inputs.lock().unwrap()["friend"]
        ));
        assert_eq!(audio.voice_volumes.lock().unwrap()["friend"], 175);
        assert!(audio.deafened.load(Ordering::Relaxed));
        old_health.fail();
        assert!(audio.take_error().is_none());
        Ok(())
    }

    pub fn failed_microphone_reopens_without_changing_mute_or_capture_processing()
    -> anyhow::Result<()> {
        use super::{Audio, AudioOutput, Ordering};
        use std::{
            sync::Arc,
            time::{Duration, Instant},
        };
        anyhow::ensure!(
            std::env::var("CAMPFIRE_TEST_MICROPHONE").as_deref() == Ok("1"),
            "Set CAMPFIRE_TEST_MICROPHONE=1 to enable native capture in memory"
        );
        let mut audio = Audio::open("")?;
        audio.microphone(|_| true, "", true)?;
        audio.microphone_gain(150);
        audio.allow_transmission(false);
        let old_health = audio.input_health.clone();
        old_health.fail();
        assert!(audio.take_error().is_some());
        audio
            .input_recovery
            .due(true, Instant::now() - Duration::from_secs(1));
        audio.recover_devices(|_| true, "", true);
        assert!(!Arc::ptr_eq(&old_health, &audio.input_health));
        assert!(!audio.input_health.failed());
        assert_eq!(audio.input_device_id(), Some(""));
        assert!(audio.muted.load(Ordering::Relaxed));
        assert_eq!(
            f32::from_bits(audio.input_gain.load(Ordering::Relaxed)),
            1.5
        );
        old_health.fail();
        assert!(audio.take_error().is_none());
        audio.microphone(|_| false, "", false)?;
        assert!(audio.input.is_none());
        audio.recover_devices(|_| true, "", false);
        assert!(audio.input.is_none());
        Ok(())
    }
}

#[cfg(feature = "test-support")]
type VoiceTrace = fn(voice_wire::VoiceHeader, &'static str);
#[cfg(feature = "test-support")]
static VOICE_TRACE: std::sync::OnceLock<VoiceTrace> = std::sync::OnceLock::new();

#[cfg(feature = "test-support")]
fn trace_voice(header: voice_wire::VoiceHeader, stage: &'static str) {
    if let Some(trace) = VOICE_TRACE.get() {
        trace(header, stage);
    }
}

pub struct Audio {
    voice_volumes: Arc<Mutex<HashMap<String, u16>>>,
    input: Option<Stream>,
    input_health: Arc<device_recovery::DeviceHealth>,
    input_recovery: device_recovery::Retry,
    output_recovery: device_recovery::Retry,
    #[cfg(feature = "test-support")]
    input_device_id: Option<String>,
    output: PreparedOutput,
    output_device_id: String,
    mixer: Mixer,
    playback_control: Arc<MixerControl>,
    screen_inputs: Mutex<HashMap<String, Arc<ScreenAudioInput>>>,
    voice_inbox: voice_inbox::VoiceInbox,
    echo_reference: Arc<echo::EchoReference>,
    muted: Arc<AtomicBool>,
    deafened: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    input_gain: Arc<AtomicU32>,
    capture_effects: Arc<AtomicU32>,
    capture_error: Arc<Mutex<Option<String>>>,
    capture_generation: Arc<AtomicU64>,
    voice_activation: Arc<AtomicU32>,
    speech_activity: Arc<AtomicBool>,
    input_clipped: Arc<AtomicBool>,
}

struct PreparedInput {
    stream: Stream,
    health: Arc<device_recovery::DeviceHealth>,
    muted: Arc<AtomicBool>,
    #[cfg(feature = "test-support")]
    id: String,
}

/// Open both streams while retaining the current devices and subscriptions.
/// Dropping an uncommitted selection never routes sound to the new devices.
#[must_use]
pub struct DeviceChange<'a> {
    audio: &'a mut Audio,
    output: Option<(String, PreparedOutput)>,
    input: Option<PreparedInput>,
}

impl DeviceChange<'_> {
    pub fn prepare_input(&mut self, sender: impl AudioPacketSender, input_id: &str) -> Result<()> {
        let health = Arc::default();
        let muted = Arc::new(AtomicBool::new(true));
        let stream =
            self.audio
                .prepare_microphone(sender, input_id, Arc::clone(&health), muted.clone())?;
        stream.play()?;
        self.input = Some(PreparedInput {
            stream,
            health,
            muted,
            #[cfg(feature = "test-support")]
            id: input_id.to_owned(),
        });
        Ok(())
    }

    pub fn commit(self) {
        let audio = self.audio;
        if let Some((id, output)) = self.output {
            audio.output.pause();
            audio.echo_reference.clear();
            audio.playback_control.start_replacement(
                audio.output.health.failed(),
                &audio.voice_inbox,
                &audio.screen_inputs,
                || output.enable(),
            );
            audio.output = output;
            audio.output_device_id = id;
            audio.output_recovery = Default::default();
        }
        if let Some(input) = self.input {
            let was_muted = audio.muted.swap(true, Ordering::AcqRel);
            audio.capture_generation.fetch_add(1, Ordering::AcqRel);
            audio.input = Some(input.stream);
            // The old callback is gone. Keep its failure isolated from the
            // replacement, which is still muted until the handoff completes.
            audio
                .capture_error
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            audio.input_health = input.health;
            audio.input_recovery = Default::default();
            #[cfg(feature = "test-support")]
            {
                audio.input_device_id = Some(input.id);
            }
            audio.level.store(0, Ordering::Relaxed);
            audio.speech_activity.store(false, Ordering::Relaxed);
            audio.input_clipped.store(false, Ordering::Relaxed);
            audio.muted = input.muted;
            audio.muted.store(was_muted, Ordering::Release);
        }
    }
}

impl Audio {
    pub fn input_level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    fn take_input_clip(&self) -> bool {
        self.input_clipped.swap(false, Ordering::Relaxed)
    }

    pub fn voice_playout_statistics(
        &self,
        now: std::time::Instant,
    ) -> Option<HashMap<String, VoicePlayoutStatistics>> {
        self.playback_control.voice_statistics(now)
    }

    pub fn open(output_id: &str) -> Result<Self> {
        let mixer: Mixer = Arc::new(Mutex::new(HashMap::new()));
        let playback_control = Arc::new(MixerControl::default());
        let voice_inbox = voice_inbox::VoiceInbox::default();
        let muted = Arc::new(AtomicBool::new(true));
        let deafened = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let echo_reference = Arc::new(echo::EchoReference::default());
        let output = PreparedOutput::prepare(
            output_id,
            mixer.clone(),
            playback_control.clone(),
            voice_inbox.clone(),
            deafened.clone(),
            echo_reference.clone(),
        )?;
        output.start_silent()?;
        output.enable();
        Ok(Self {
            voice_volumes: Arc::default(),
            input: None,
            input_health: Arc::default(),
            input_recovery: Default::default(),
            output_recovery: Default::default(),
            #[cfg(feature = "test-support")]
            input_device_id: None,
            output,
            output_device_id: output_id.to_owned(),
            mixer,
            playback_control,
            screen_inputs: Mutex::default(),
            voice_inbox,
            echo_reference,
            muted,
            deafened,
            level,
            input_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            capture_effects: Arc::new(AtomicU32::new(CaptureEffects::default().encode())),
            capture_error: Arc::default(),
            capture_generation: Arc::default(),
            voice_activation: Arc::new(AtomicU32::new(VoiceActivation::default().encode())),
            speech_activity: Arc::new(AtomicBool::new(false)),
            input_clipped: Arc::new(AtomicBool::new(false)),
        })
    }
    /// Prepare the room's playback callback without taking ownership of its subscription.
    pub fn voice_sink(
        &self,
        volumes: &HashMap<String, u16>,
    ) -> impl Fn(String, Bytes) + Send + Sync + 'static {
        *self
            .voice_volumes
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = volumes.clone();
        let inbox = self.voice_inbox.clone();
        let deafened = self.deafened.clone();
        let volumes = self.voice_volumes.clone();
        move |peer, packet| {
            let generation = inbox.generation();
            if deafened.load(Ordering::Acquire) {
                return;
            }
            // Keep a volume change ordered with its pending-inbox reset.
            let volumes = volumes.lock().unwrap_or_else(|error| error.into_inner());
            let volume = volumes.get(&peer).copied().unwrap_or(100);
            inbox.receive_in_generation(peer, &packet, volume, generation);
        }
    }

    #[cfg(feature = "test-support")]
    pub fn input_device_id(&self) -> Option<&str> {
        self.input_device_id.as_deref()
    }
    pub fn change_output(&mut self, output_id: &str) -> Result<()> {
        self.prepare_device_change(Some(output_id))?.commit();
        Ok(())
    }

    pub fn prepare_device_change(&mut self, output_id: Option<&str>) -> Result<DeviceChange<'_>> {
        let output = if let Some(id) = output_id
            && (self.output_device_id != id || self.output.health.failed())
        {
            let output = PreparedOutput::prepare(
                id,
                self.mixer.clone(),
                self.playback_control.clone(),
                self.voice_inbox.clone(),
                self.deafened.clone(),
                self.echo_reference.clone(),
            )?;
            output.start_silent()?;
            Some((id.to_owned(), output))
        } else {
            None
        };
        Ok(DeviceChange {
            audio: self,
            output,
            input: None,
        })
    }

    pub fn microphone(
        &mut self,
        sender: impl AudioPacketSender,
        input_id: &str,
        enabled: bool,
    ) -> Result<()> {
        if !enabled {
            self.capture_generation.fetch_add(1, Ordering::AcqRel);
            self.input.take();
            self.capture_error
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            self.input_health = Arc::default();
            self.input_recovery = Default::default();
            #[cfg(feature = "test-support")]
            {
                self.input_device_id = None;
            }
            self.level.store(0, Ordering::Relaxed);
            self.speech_activity.store(false, Ordering::Relaxed);
            self.input_clipped.store(false, Ordering::Relaxed);
            return Ok(());
        }
        let mut change = self.prepare_device_change(None)?;
        change.prepare_input(sender, input_id)?;
        change.commit();
        Ok(())
    }

    /// Reopen failed devices on the session worker, preserving the existing
    /// mixer, subscriptions and screen-audio inputs. A selected missing device
    /// is retried with bounded backoff instead of silently choosing another.
    pub fn recover_devices(
        &mut self,
        sender: impl AudioPacketSender,
        input_id: &str,
        capture_enabled: bool,
    ) {
        let now = std::time::Instant::now();
        if self.output_recovery.due(self.output.health.failed(), now) {
            let output_id = self.output_device_id.clone();
            let recovered = self.change_output(&output_id).is_ok();
            self.output_recovery.attempted(recovered, now);
        }
        if self
            .input_recovery
            .due(capture_enabled && self.input_health.failed(), now)
        {
            let recovered = self.microphone(sender, input_id, true).is_ok();
            self.input_recovery.attempted(recovered, now);
        }
    }
    fn microphone_gain(&self, percent: u16) {
        self.input_gain.store(
            (f32::from(percent.min(MAX_MICROPHONE_GAIN_PERCENT)) / 100.0).to_bits(),
            Ordering::Relaxed,
        );
    }
    fn set_echo_cancellation(&self, enabled: bool) {
        self.echo_reference.set_enabled(enabled);
    }
    fn set_capture_effects(&self, effects: CaptureEffects) {
        self.capture_effects
            .store(effects.encode(), Ordering::Relaxed);
    }
    fn set_voice_activation(&self, preferences: VoiceActivation) {
        self.voice_activation
            .store(preferences.encode(), Ordering::Relaxed);
    }
}

impl AudioOutput for Audio {
    type OpenError = anyhow::Error;
    type StreamError = String;

    fn open(device: &str) -> Result<Self, Self::OpenError> {
        Audio::open(device)
    }

    fn allow_transmission(&self, allowed: bool) {
        let muted = !allowed;
        if self.muted.load(Ordering::Acquire) != muted {
            self.capture_generation.fetch_add(1, Ordering::AcqRel);
            self.muted.store(muted, Ordering::Release);
        }
    }

    fn set_deafened(&self, deafened: bool) {
        if self.deafened.load(Ordering::Acquire) != deafened {
            self.capture_generation.fetch_add(1, Ordering::AcqRel);
            self.deafened.store(deafened, Ordering::Release);
            if deafened {
                self.playback_control
                    .discard_playback(&self.voice_inbox, &self.screen_inputs);
            }
        }
    }

    fn configure_capture(&self, processing: InputProcessing) {
        self.microphone_gain(processing.gain_percent);
        self.set_echo_cancellation(processing.echo_cancellation);
        self.set_capture_effects(processing.effects);
        self.set_voice_activation(processing.activation);
    }

    fn input_activity(&self) -> InputActivity {
        InputActivity {
            clipped: self.take_input_clip(),
            speech_detected: self.speech_activity.swap(false, Ordering::Relaxed),
        }
    }

    fn take_error(&self) -> Option<Self::StreamError> {
        if let Some(error) = self
            .capture_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            self.input_health.fail();
            // This specific processing error is the notice; retain the failure
            // flag so device recovery also replaces the stopped capture worker.
            self.input_health.take_notice();
            Some(error)
        } else if self.output.health.take_notice() {
            Some("Не удалось воспроизвести звук. Проверь устройство вывода".into())
        } else if self.input_health.take_notice() {
            Some("Микрофон недоступен. Проверь подключение устройства".into())
        } else {
            None
        }
    }
}
