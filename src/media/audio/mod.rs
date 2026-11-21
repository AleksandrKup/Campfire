use anyhow::Result;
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
mod devices;
mod echo;
mod packet_sender;
mod playback;
#[cfg(all(test, windows))]
mod resource_soak;
mod voice_inbox;
pub(crate) use packet_sender::AudioPacketSender;
#[cfg(test)]
mod tests;
#[cfg(test)]
use capture::MicrophonePacketizer;
#[cfg(all(test, windows))]
pub(crate) use capture::probe_tone_packets;
pub(crate) use capture_processing::{CaptureEffects, NoiseSuppression};
use devices::PreparedOutput;
pub use devices::{DeviceList, devices};
use playback::Mixer;
#[cfg(test)]
use playback::{OutputMixer, PlaybackChannel, VoicePlayback};

pub(crate) const MAX_MICROPHONE_GAIN_PERCENT: u16 = 1000;

pub struct Audio {
    input: Option<Stream>,
    input_device_id: Option<String>,
    output: PreparedOutput,
    output_device_id: String,
    mixer: Mixer,
    voice_inbox: voice_inbox::VoiceInbox,
    echo_reference: Arc<echo::EchoReference>,
    pub muted: Arc<AtomicBool>,
    pub deafened: Arc<AtomicBool>,
    pub level: Arc<AtomicU32>,
    input_gain: Arc<AtomicU32>,
    capture_effects: Arc<AtomicU8>,
    voice_activation: Arc<AtomicU32>,
    pub transmitting: Arc<AtomicBool>,
    pub input_clipped: Arc<AtomicBool>,
    pub errors: std::sync::mpsc::Receiver<String>,
    error_sender: std::sync::mpsc::Sender<String>,
}
impl Audio {
    pub fn open(output_id: &str) -> Result<Self> {
        let mixer: Mixer = Arc::new(Mutex::new(HashMap::new()));
        let voice_inbox = voice_inbox::VoiceInbox::default();
        let muted = Arc::new(AtomicBool::new(true));
        let deafened = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let echo_reference = Arc::new(echo::EchoReference::default());
        let (error_sender, errors) = std::sync::mpsc::channel();
        let output = PreparedOutput::prepare(
            output_id,
            mixer.clone(),
            voice_inbox.clone(),
            deafened.clone(),
            echo_reference.clone(),
            &error_sender,
        )?;
        output.start()?;
        Ok(Self {
            input: None,
            input_device_id: None,
            output,
            output_device_id: output_id.to_owned(),
            mixer,
            voice_inbox,
            echo_reference,
            muted,
            deafened,
            level,
            input_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            capture_effects: Arc::new(AtomicU8::new(CaptureEffects::default().encode())),
            voice_activation: Arc::new(AtomicU32::new(
                crate::media::voice_activation::VoiceActivation::default().encode(),
            )),
            transmitting: Arc::new(AtomicBool::new(false)),
            input_clipped: Arc::new(AtomicBool::new(false)),
            errors,
            error_sender,
        })
    }
    pub fn output_device_id(&self) -> &str {
        &self.output_device_id
    }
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
            self.input_device_id = None;
            self.level.store(0, Ordering::Relaxed);
            self.transmitting.store(false, Ordering::Relaxed);
            self.input_clipped.store(false, Ordering::Relaxed);
            return Ok(());
        }
        let was_muted = self.muted.swap(true, Ordering::Relaxed);
        let result = (|| -> Result<()> {
            let stream = self.prepare_microphone(sender, input_id)?;
            stream.play()?;
            self.input = Some(stream);
            self.input_device_id = Some(input_id.to_owned());
            self.level.store(0, Ordering::Relaxed);
            self.transmitting.store(false, Ordering::Relaxed);
            self.input_clipped.store(false, Ordering::Relaxed);
            Ok(())
        })();
        self.muted.store(was_muted, Ordering::Relaxed);
        result
    }
    pub fn microphone_gain(&self, percent: u16) {
        self.input_gain.store(
            (f32::from(percent.min(MAX_MICROPHONE_GAIN_PERCENT)) / 100.0).to_bits(),
            Ordering::Relaxed,
        );
    }
    pub fn set_echo_cancellation(&self, enabled: bool) {
        self.echo_reference.set_enabled(enabled);
    }
    pub fn set_capture_effects(&self, effects: CaptureEffects) {
        self.capture_effects
            .store(effects.encode(), Ordering::Relaxed);
    }
    pub fn set_voice_activation(
        &self,
        preferences: crate::media::voice_activation::VoiceActivation,
    ) {
        self.voice_activation
            .store(preferences.encode(), Ordering::Relaxed);
    }
}
