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
        atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
    },
};

mod capture;
mod capture_processing;
pub mod desktop_capture;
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
    pub use super::capture_processing::test_support as capture_processing;
    pub use super::limiter::test_support as limiter;
    pub use super::voice_activation::test_support as voice_activation;
    pub use super::voice_buffer::test_support as voice_buffer;
    pub use super::voice_inbox::test_support as voice_inbox;
    pub use super::voice_output::test_support as voice_output;
    pub use super::voice_resampler::test_support as voice_resampler;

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
    capture_effects: Arc<AtomicU8>,
    voice_activation: Arc<AtomicU32>,
    speech_activity: Arc<AtomicBool>,
    input_clipped: Arc<AtomicBool>,
    errors: std::sync::mpsc::Receiver<String>,
    error_sender: std::sync::mpsc::Sender<String>,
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
        let (error_sender, errors) = std::sync::mpsc::channel();
        let output = PreparedOutput::prepare(
            output_id,
            mixer.clone(),
            playback_control.clone(),
            voice_inbox.clone(),
            deafened.clone(),
            echo_reference.clone(),
            &error_sender,
        )?;
        output.start()?;
        Ok(Self {
            voice_volumes: Arc::default(),
            input: None,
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
            capture_effects: Arc::new(AtomicU8::new(CaptureEffects::default().encode())),
            voice_activation: Arc::new(AtomicU32::new(VoiceActivation::default().encode())),
            speech_activity: Arc::new(AtomicBool::new(false)),
            input_clipped: Arc::new(AtomicBool::new(false)),
            errors,
            error_sender,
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
            if deafened.load(Ordering::Relaxed) {
                return;
            }
            // Keep a volume change ordered with its pending-inbox reset.
            let volumes = volumes.lock().unwrap_or_else(|error| error.into_inner());
            let volume = volumes.get(&peer).copied().unwrap_or(100);
            inbox.receive(peer, &packet, volume);
        }
    }

    #[cfg(feature = "test-support")]
    pub fn input_device_id(&self) -> Option<&str> {
        self.input_device_id.as_deref()
    }
    pub fn change_output(&mut self, output_id: &str) -> Result<()> {
        if self.output_device_id == output_id {
            return Ok(());
        }
        let replacement = PreparedOutput::prepare(
            output_id,
            self.mixer.clone(),
            self.playback_control.clone(),
            self.voice_inbox.clone(),
            self.deafened.clone(),
            self.echo_reference.clone(),
            &self.error_sender,
        )?;
        self.output.pause();
        self.echo_reference.clear();
        if let Err(error) = replacement.start() {
            if let Err(rollback) = self.output.start() {
                return Err(error.context(format!(
                    "Не удалось восстановить прежнее устройство: {rollback}"
                )));
            }
            return Err(error);
        }
        self.output = replacement;
        self.output_device_id = output_id.to_owned();
        Ok(())
    }
    pub fn microphone(
        &mut self,
        sender: impl AudioPacketSender,
        input_id: &str,
        enabled: bool,
    ) -> Result<()> {
        if !enabled {
            self.input.take();
            #[cfg(feature = "test-support")]
            {
                self.input_device_id = None;
            }
            self.level.store(0, Ordering::Relaxed);
            self.speech_activity.store(false, Ordering::Relaxed);
            self.input_clipped.store(false, Ordering::Relaxed);
            return Ok(());
        }
        let was_muted = self.muted.swap(true, Ordering::Relaxed);
        let result = (|| -> Result<()> {
            let stream = self.prepare_microphone(sender, input_id)?;
            stream.play()?;
            self.input = Some(stream);
            #[cfg(feature = "test-support")]
            {
                self.input_device_id = Some(input_id.to_owned());
            }
            self.level.store(0, Ordering::Relaxed);
            self.speech_activity.store(false, Ordering::Relaxed);
            self.input_clipped.store(false, Ordering::Relaxed);
            Ok(())
        })();
        self.muted.store(was_muted, Ordering::Relaxed);
        result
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
        self.muted.store(!allowed, Ordering::Relaxed);
    }

    fn set_deafened(&self, deafened: bool) {
        self.deafened.store(deafened, Ordering::Relaxed);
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
        self.errors.try_recv().ok()
    }
}
