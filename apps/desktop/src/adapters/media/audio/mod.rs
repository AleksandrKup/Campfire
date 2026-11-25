use anyhow::Result;
use campfire_application::voice::{AudioOutput, InputActivity};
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
mod limiter;
mod packet_sender;
mod playback;
mod screen_audio;
pub(crate) mod session;
pub(crate) use screen_audio::ScreenAudioInput;
#[cfg(all(test, windows))]
mod resource_soak;
mod voice_inbox;
mod voice_output;
mod voice_resampler;
pub(crate) mod workspace;
pub(crate) use packet_sender::AudioPacketSender;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use campfire_application::voice::settings::NoiseSuppression;
pub(crate) use campfire_application::voice::settings::{
    CaptureEffects, InputProcessing, MAX_MICROPHONE_GAIN_PERCENT,
};
#[cfg(test)]
use capture::MicrophonePacketizer;
#[cfg(all(test, windows))]
pub(crate) use capture::probe_tone_packets;
use devices::PreparedOutput;
#[cfg(test)]
pub(crate) use devices::devices;
use playback::Mixer;
#[cfg(test)]
use playback::{OutputMixer, PlaybackChannel, VoicePlayback};

pub(crate) struct Audio {
    voice_subscription: Option<crate::networking::room::VoiceSubscription>,
    voice_volumes: Arc<Mutex<HashMap<String, u16>>>,
    input: Option<Stream>,
    input_device_id: Option<String>,
    output: PreparedOutput,
    output_device_id: String,
    mixer: Mixer,
    voice_inbox: voice_inbox::VoiceInbox,
    echo_reference: Arc<echo::EchoReference>,
    muted: Arc<AtomicBool>,
    deafened: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    input_gain: Arc<AtomicU32>,
    capture_effects: Arc<AtomicU8>,
    voice_activation: Arc<AtomicU32>,
    transmitting: Arc<AtomicBool>,
    input_clipped: Arc<AtomicBool>,
    errors: std::sync::mpsc::Receiver<String>,
    error_sender: std::sync::mpsc::Sender<String>,
}
impl Audio {
    pub(crate) fn input_level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    pub(crate) fn take_input_clip(&self) -> bool {
        self.input_clipped.swap(false, Ordering::Relaxed)
    }

    #[allow(
        dead_code,
        reason = "Iced has not connected per-participant voice statistics"
    )]
    pub(crate) fn voice_playout_statistics(
        &self,
        now: std::time::Instant,
    ) -> Option<HashMap<String, crate::media::voice_buffer::VoicePlayoutStatistics>> {
        let voices = self.mixer.try_lock().ok()?;
        Some(
            voices
                .iter()
                .filter_map(|(peer, channel)| {
                    let statistics = channel.voice_playback.as_ref()?.buffer.statistics(now)?;
                    Some((peer.clone(), statistics))
                })
                .collect(),
        )
    }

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
            voice_subscription: None,
            voice_volumes: Arc::default(),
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
    #[allow(
        dead_code,
        reason = "Iced has not connected live audio device selection"
    )]
    pub fn output_device_id(&self) -> &str {
        &self.output_device_id
    }

    pub(crate) fn receive_voice_from(
        &mut self,
        events: &crate::networking::room::VoiceEvents,
        volumes: &HashMap<String, u16>,
    ) {
        self.voice_subscription.take();
        *self
            .voice_volumes
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = volumes.clone();
        let inbox = self.voice_inbox.clone();
        let deafened = self.deafened.clone();
        let volumes = self.voice_volumes.clone();
        self.voice_subscription = Some(events.subscribe(move |peer, packet| {
            if deafened.load(Ordering::Relaxed) {
                return;
            }
            // Keep a volume change ordered with its pending-inbox reset.
            let volumes = volumes.lock().unwrap_or_else(|error| error.into_inner());
            inbox.receive(
                peer.clone(),
                &packet,
                volumes.get(&peer).copied().unwrap_or(100),
            );
        }));
    }

    pub(crate) fn stop_receiving_voice(&mut self) {
        self.voice_subscription.take();
        self.clear_voice_playback();
    }

    #[cfg(all(test, windows))]
    pub(crate) fn has_voice_playback(&self, peer: &str, session: u64, volume_percent: u16) -> bool {
        self.mixer.lock().unwrap().get(peer).is_some_and(|channel| {
            channel.session == Some(session)
                && channel.voice_playback.is_some()
                && (channel.gain - f32::from(volume_percent) / 100.0).abs() < 0.001
        })
    }
    #[allow(
        dead_code,
        reason = "Iced has not connected live audio device selection"
    )]
    pub fn input_device_id(&self) -> Option<&str> {
        self.input_device_id.as_deref()
    }
    #[allow(
        dead_code,
        reason = "Iced has not connected live audio device selection"
    )]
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
            transmitting_level: self
                .transmitting
                .load(Ordering::Relaxed)
                .then(|| self.input_level()),
        }
    }

    fn take_error(&self) -> Option<Self::StreamError> {
        self.errors.try_recv().ok()
    }
}
