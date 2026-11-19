use crate::voice_codec::{
    self, FRAME_SAMPLES as VOICE_SAMPLES_PER_PACKET, SAMPLE_RATE as VOICE_SAMPLE_RATE,
};
use anyhow::{Context, Result, bail};
use bytes::Bytes;
use cpal::{
    SampleFormat, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};
use tokio::sync::mpsc;

struct VoicePlayback {
    buffer: crate::voice_buffer::VoiceBuffer,
    decoder: voice_codec::VoiceDecoder,
}

struct PlaybackChannel {
    samples: VecDeque<[f32; 2]>,
    current: [f32; 2],
    sequence: Option<u64>,
    session: Option<u64>,
    retired_voice_sessions: VecDeque<u64>,
    phase: f64,
    rate: u32,
    gain: f32,
    voice_playback: Option<VoicePlayback>,
}
impl Default for PlaybackChannel {
    fn default() -> Self {
        Self {
            samples: VecDeque::new(),
            current: [0.0; 2],
            sequence: None,
            session: None,
            retired_voice_sessions: VecDeque::new(),
            phase: 0.0,
            rate: VOICE_SAMPLE_RATE,
            gain: 1.0,
            voice_playback: None,
        }
    }
}
impl PlaybackChannel {
    fn set_gain(&mut self, gain: f32) {
        self.gain = if gain.is_finite() {
            gain.clamp(0.0, 2.0)
        } else {
            1.0
        };
        if self.gain == 0.0 {
            self.samples.clear();
            self.current = [0.0; 2];
            self.voice_playback = None;
        }
    }

    fn reset_session(&mut self, session: u64) {
        if self.session != Some(session) {
            self.samples.clear();
            self.current = [0.0; 2];
            self.voice_playback = None;
            self.sequence = None;
            self.phase = 0.0;
            self.session = Some(session);
        }
    }

    fn accepts_voice_session(&mut self, session: u64) -> bool {
        if self.session == Some(session) {
            return true;
        }
        if self.retired_voice_sessions.contains(&session) {
            return false;
        }
        if let Some(previous) = self.session {
            const RETIRED_SESSION_LIMIT: usize = 8;
            if self.retired_voice_sessions.len() == RETIRED_SESSION_LIMIT {
                self.retired_voice_sessions.pop_front();
            }
            self.retired_voice_sessions.push_back(previous);
        }
        self.reset_session(session);
        true
    }
}
type Mixer = Arc<Mutex<HashMap<String, PlaybackChannel>>>;
struct PreparedOutput {
    stream: Stream,
    enabled: Arc<AtomicBool>,
}
impl PreparedOutput {
    fn prepare(
        output_id: &str,
        mixer: Mixer,
        deafened: Arc<AtomicBool>,
        error_sender: &std::sync::mpsc::Sender<String>,
    ) -> Result<Self> {
        let host = cpal::default_host();
        let output = if output_id.is_empty() {
            host.default_output_device()
        } else {
            host.device_by_id(&output_id.parse()?)
        }
        .context("Наушники или колонки не найдены")?;
        let config = output.default_output_config()?;
        let sender = error_sender.clone();
        let enabled = Arc::new(AtomicBool::new(false));
        let mut playback = OutputMixer {
            enabled: enabled.clone(),
            mixer: mixer.clone(),
            deafened: deafened.clone(),
            output_rate: config.sample_rate(),
            channels: config.channels() as usize,
        };
        let error = move |error: cpal::Error| {
            if error.kind() != cpal::ErrorKind::Xrun {
                let _ =
                    sender.send("Не удалось воспроизвести звук. Проверь устройство вывода".into());
            }
        };
        let stream = match config.sample_format() {
            SampleFormat::F32 => output.build_output_stream(
                config.config(),
                move |data: &mut [f32], _: &_| playback.render_output(data, |sample| sample),
                error,
                None,
            )?,
            SampleFormat::I16 => output.build_output_stream(
                config.config(),
                move |data: &mut [i16], _: &_| {
                    playback.render_output(data, |sample| (sample * 32767.0) as i16)
                },
                error,
                None,
            )?,
            SampleFormat::U16 => output.build_output_stream(
                config.config(),
                move |data: &mut [u16], _: &_| {
                    playback.render_output(data, |sample| ((sample + 1.0) * 32767.5) as u16)
                },
                error,
                None,
            )?,
            _ => bail!("Формат устройства вывода пока не поддерживается"),
        };
        Ok(Self { stream, enabled })
    }
    fn start(&self) -> Result<()> {
        self.enabled.store(true, Ordering::Relaxed);
        if let Err(error) = self.stream.play() {
            self.enabled.store(false, Ordering::Relaxed);
            return Err(error.into());
        }
        Ok(())
    }
    fn pause(&self) {
        self.enabled.store(false, Ordering::Relaxed);
        let _ = self.stream.pause();
    }
}
pub struct Audio {
    input: Option<Stream>,
    input_device_id: Option<String>,
    output: PreparedOutput,
    output_device_id: String,
    mixer: Mixer,
    pub muted: Arc<AtomicBool>,
    pub deafened: Arc<AtomicBool>,
    pub level: Arc<AtomicU32>,
    input_gain: Arc<AtomicU32>,
    voice_activation: Arc<AtomicU32>,
    pub transmitting: Arc<AtomicBool>,
    pub input_clipped: Arc<AtomicBool>,
    pub errors: std::sync::mpsc::Receiver<String>,
    error_sender: std::sync::mpsc::Sender<String>,
}
impl Audio {
    pub fn open(output_id: &str) -> Result<Self> {
        let mixer: Mixer = Arc::new(Mutex::new(HashMap::new()));
        let muted = Arc::new(AtomicBool::new(true));
        let deafened = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let (error_sender, errors) = std::sync::mpsc::channel();
        let output =
            PreparedOutput::prepare(output_id, mixer.clone(), deafened.clone(), &error_sender)?;
        output.start()?;
        Ok(Self {
            input: None,
            input_device_id: None,
            output,
            output_device_id: output_id.to_owned(),
            mixer,
            muted,
            deafened,
            level,
            input_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            voice_activation: Arc::new(AtomicU32::new(
                crate::voice_activation::VoiceActivation::default().encode(),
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
            self.deafened.clone(),
            &self.error_sender,
        )?;
        self.output.pause();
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
        sender: mpsc::Sender<Bytes>,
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
    fn prepare_microphone(&self, sender: mpsc::Sender<Bytes>, input_id: &str) -> Result<Stream> {
        let host = cpal::default_host();
        let input = if input_id.is_empty() {
            host.default_input_device()
        } else {
            host.device_by_id(&input_id.parse()?)
        }
        .context("Микрофон не найден")?;
        let config = input.default_input_config()?;
        let mut capture = MicrophonePacketizer {
            phase: 0,
            rate: config.sample_rate(),
            channels: config.channels() as usize,
            pending: Vec::with_capacity(VOICE_SAMPLES_PER_PACKET),
            sequence: 0,
            session: rand::random(),
            encoder: voice_codec::VoiceEncoder::new()
                .context("Не удалось запустить кодировщик Opus")?,
            sender,
            muted: self.muted.clone(),
            deafened: self.deafened.clone(),
            level: self.level.clone(),
            input_gain: self.input_gain.clone(),
            voice_activation: self.voice_activation.clone(),
            activation_gate: crate::voice_activation::ActivationGate::default(),
            transmitting: self.transmitting.clone(),
            input_clipped: self.input_clipped.clone(),
        };
        let sender = self.error_sender.clone();
        let error = move |error: cpal::Error| {
            if error.kind() != cpal::ErrorKind::Xrun {
                let _ = sender.send("Микрофон недоступен. Проверь подключение устройства".into());
            }
        };
        let stream = match config.sample_format() {
            SampleFormat::F32 => input.build_input_stream(
                config.config(),
                move |data: &[f32], _: &_| capture.packetize_input(data, |sample| sample),
                error,
                None,
            )?,
            SampleFormat::I16 => input.build_input_stream(
                config.config(),
                move |data: &[i16], _: &_| {
                    capture.packetize_input(data, |sample| sample as f32 / 32768.0)
                },
                error,
                None,
            )?,
            SampleFormat::U16 => input.build_input_stream(
                config.config(),
                move |data: &[u16], _: &_| {
                    capture.packetize_input(data, |sample| (sample as f32 - 32768.0) / 32768.0)
                },
                error,
                None,
            )?,
            _ => bail!("Формат микрофона пока не поддерживается"),
        };
        Ok(stream)
    }
    pub fn microphone_gain(&self, percent: u16) {
        self.input_gain.store(
            (percent.min(200) as f32 / 100.0).to_bits(),
            Ordering::Relaxed,
        );
    }
    pub fn set_voice_activation(&self, preferences: crate::voice_activation::VoiceActivation) {
        self.voice_activation
            .store(preferences.encode(), Ordering::Relaxed);
    }
    pub fn receive(&self, peer: String, packet: &Bytes) {
        self.receive_with_volume(peer, packet, 100);
    }
    pub fn receive_with_volume(&self, peer: String, packet: &Bytes, volume_percent: u16) {
        if self.deafened.load(Ordering::Relaxed) {
            return;
        }
        let Some((header, payload)) = voice_codec::parse_packet(packet) else {
            return;
        };
        let Ok(mut mixer) = self.mixer.try_lock() else {
            return;
        };
        let voice = mixer.entry(peer).or_default();
        voice.set_gain(f32::from(volume_percent.min(200)) / 100.0);
        if voice.gain == 0.0 || !voice.accepts_voice_session(header.session) {
            return;
        }
        if voice.voice_playback.is_none() {
            let Ok(decoder) = voice_codec::VoiceDecoder::new() else {
                return;
            };
            voice.voice_playback = Some(VoicePlayback {
                buffer: Default::default(),
                decoder,
            });
        }
        if let Some(playback) = &mut voice.voice_playback {
            playback
                .buffer
                .insert(header.sequence, payload, std::time::Instant::now());
        }
    }
    pub fn receive_system(&self, peer: &str, bytes: &[u8]) {
        if bytes.len() != 980 || &bytes[..4] != b"CFA2" || self.deafened.load(Ordering::Relaxed) {
            return;
        }
        let samples = bytes[20..].as_chunks::<4>().0.iter().map(|sample_bytes| {
            [
                i16::from_le_bytes([sample_bytes[0], sample_bytes[1]]) as f32 / 32768.0,
                i16::from_le_bytes([sample_bytes[2], sample_bytes[3]]) as f32 / 32768.0,
            ]
        });
        let session = u64::from_be_bytes(bytes[4..12].try_into().unwrap());
        let sequence = u64::from_be_bytes(bytes[12..20].try_into().unwrap());
        let Ok(mut mixer) = self.mixer.try_lock() else {
            return;
        };
        let voice = mixer.entry(format!("screen:{peer}")).or_default();
        voice.rate = 48_000;
        if voice.gain == 0.0 {
            voice.samples.clear();
            return;
        }
        voice.reset_session(session);
        if let Some(last) = voice.sequence {
            if sequence <= last {
                return;
            }
            voice.samples.extend(std::iter::repeat_n(
                [0.0; 2],
                sequence.saturating_sub(last + 1).min(3) as usize * 240,
            ));
        }
        voice.sequence = Some(sequence);
        if voice.samples.len() > voice.rate as usize / 10 {
            voice.samples.clear();
        }
        voice.samples.extend(samples);
    }
    pub fn stream_volume(&self, peer: &str, volume: f32) {
        self.set_channel_volume(&format!("screen:{peer}"), volume);
    }
    pub fn voice_volume(&self, peer: &str, volume_percent: u16) {
        self.set_channel_volume(peer, f32::from(volume_percent.min(200)) / 100.0);
    }
    fn set_channel_volume(&self, key: &str, volume: f32) {
        if let Ok(mut mixer) = self.mixer.lock() {
            let voice = mixer.entry(key.to_owned()).or_default();
            voice.set_gain(volume);
        }
    }
    pub fn remove_peer(&self, peer: &str) {
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.remove(peer);
            mixer.remove(&format!("screen:{peer}"));
        }
    }
    pub fn ringtone(&self, volume_percent: u16) {
        self.play_notification(
            "__ring",
            crate::notification_sounds::ringtone_samples(),
            volume_percent,
        );
    }
    pub fn participant_sound(
        &self,
        kind: crate::notification_sounds::ActivitySound,
        volume_percent: u16,
    ) {
        self.play_notification(
            "__activity",
            crate::notification_sounds::activity_samples(kind),
            volume_percent,
        );
    }
    fn play_notification(&self, channel: &str, samples: Vec<[f32; 2]>, volume_percent: u16) {
        if volume_percent == 0 {
            self.remove_peer(channel);
            return;
        }
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.insert(
                channel.into(),
                PlaybackChannel {
                    samples: samples.into(),
                    gain: f32::from(volume_percent.min(100)) / 100.0,
                    rate: 48_000,
                    ..Default::default()
                },
            );
        }
    }
    pub fn notification_volume(&self, volume_percent: u16) {
        if let Ok(mut channels) = self.mixer.lock() {
            set_notification_gains(&mut channels, volume_percent);
        }
    }
}
fn set_notification_gains(channels: &mut HashMap<String, PlaybackChannel>, volume_percent: u16) {
    let gain = f32::from(volume_percent.min(100)) / 100.0;
    for key in ["__ring", "__activity"] {
        channels.entry(key.into()).or_default().set_gain(gain);
    }
}
struct MicrophonePacketizer {
    phase: u32,
    rate: u32,
    channels: usize,
    pending: Vec<i16>,
    sequence: u64,
    session: u64,
    encoder: voice_codec::VoiceEncoder,
    sender: mpsc::Sender<Bytes>,
    muted: Arc<AtomicBool>,
    deafened: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    input_gain: Arc<AtomicU32>,
    voice_activation: Arc<AtomicU32>,
    activation_gate: crate::voice_activation::ActivationGate,
    transmitting: Arc<AtomicBool>,
    input_clipped: Arc<AtomicBool>,
}
impl MicrophonePacketizer {
    fn packetize_input<T: Copy>(&mut self, data: &[T], convert: impl Fn(T) -> f32) {
        if self.muted.load(Ordering::Relaxed) || self.deafened.load(Ordering::Relaxed) {
            self.pending.clear();
            self.activation_gate.reset();
            self.transmitting.store(false, Ordering::Relaxed);
            self.level.store(0, Ordering::Relaxed);
            return;
        }
        let mut peak = 0.0f32;
        let gain = f32::from_bits(self.input_gain.load(Ordering::Relaxed));
        let activation = crate::voice_activation::VoiceActivation::decode(
            self.voice_activation.load(Ordering::Relaxed),
        );
        for frame in data.chunks_exact(self.channels) {
            let mono = frame.iter().map(|&sample| convert(sample)).sum::<f32>()
                / self.channels as f32
                * gain;
            peak = peak.max(mono.abs());
            self.phase += VOICE_SAMPLE_RATE;
            while self.phase >= self.rate {
                self.phase -= self.rate;
                self.pending.push((mono.clamp(-1.0, 1.0) * 32767.0) as i16);
                if self.pending.len() == VOICE_SAMPLES_PER_PACKET {
                    let allowed = self
                        .activation_gate
                        .permits_packet(&self.pending, activation);
                    self.transmitting.store(allowed, Ordering::Relaxed);
                    if !allowed {
                        self.pending.clear();
                        continue;
                    }
                    let header = voice_codec::VoiceHeader {
                        session: self.session,
                        sequence: self.sequence,
                    };
                    let packet = self.encoder.encode(header, &self.pending);
                    self.pending.clear();
                    self.sequence += 1;
                    if let Ok(packet) = packet {
                        let _ = self.sender.try_send(packet);
                    }
                }
            }
        }
        self.level.store(peak.to_bits(), Ordering::Relaxed);
        if peak >= 1.0 {
            self.input_clipped.store(true, Ordering::Relaxed);
        }
    }
}
struct OutputMixer {
    enabled: Arc<AtomicBool>,
    mixer: Mixer,
    deafened: Arc<AtomicBool>,
    output_rate: u32,
    channels: usize,
}

#[cfg(test)]
pub(crate) fn probe_tone_packets() -> Vec<Bytes> {
    let (sender, mut receiver) = mpsc::channel(128);
    let mut capture = MicrophonePacketizer {
        phase: 0,
        rate: VOICE_SAMPLE_RATE,
        channels: 1,
        pending: Vec::new(),
        sequence: 0,
        session: rand::random(),
        encoder: voice_codec::VoiceEncoder::new().unwrap(),
        sender,
        muted: Arc::new(AtomicBool::new(false)),
        deafened: Arc::new(AtomicBool::new(false)),
        level: Arc::new(AtomicU32::new(0)),
        input_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
        voice_activation: Arc::new(AtomicU32::new(
            crate::voice_activation::VoiceActivation::default().encode(),
        )),
        activation_gate: crate::voice_activation::ActivationGate::default(),
        transmitting: Arc::new(AtomicBool::new(false)),
        input_clipped: Arc::new(AtomicBool::new(false)),
    };
    let samples: Vec<f32> = (0..VOICE_SAMPLE_RATE * 2)
        .map(|sample_index| {
            (std::f32::consts::TAU * 997.0 * sample_index as f32 / VOICE_SAMPLE_RATE as f32).sin()
                * 0.05
        })
        .collect();
    capture.packetize_input(&samples, |sample| sample);
    let mut packets = Vec::new();
    while let Ok(packet) = receiver.try_recv() {
        packets.push(packet);
    }
    assert_eq!(packets.len(), 100);
    packets
}
impl OutputMixer {
    fn render_output<T: Copy>(&mut self, data: &mut [T], convert: impl Fn(f32) -> T) {
        if !self.enabled.load(Ordering::Relaxed) {
            data.fill(convert(0.0));
            return;
        }
        let Ok(mut voices) = self.mixer.try_lock() else {
            data.fill(convert(0.0));
            return;
        };
        let deafened = self.deafened.load(Ordering::Relaxed);
        let now = std::time::Instant::now();
        for frame in data.chunks_exact_mut(self.channels) {
            let mut mixed = [0.0f32; 2];
            for voice in voices.values_mut() {
                voice.phase += voice.rate as f64 / self.output_rate as f64;
                while voice.phase >= 1.0 {
                    voice.phase -= 1.0;
                    if voice.samples.is_empty()
                        && let Some(playback) = &mut voice.voice_playback
                        && let Some(frame) = playback.buffer.pop_packet(now)
                    {
                        let samples = playback
                            .decoder
                            .decode(frame.sequence, frame.payload.as_deref());
                        voice
                            .samples
                            .extend(samples.into_iter().map(|value| [value; 2]));
                    }
                    voice.current = voice.samples.pop_front().unwrap_or([0.0; 2]);
                }
                mixed[0] += voice.current[0] * voice.gain;
                mixed[1] += voice.current[1] * voice.gain;
            }
            if deafened {
                mixed = [0.0; 2];
            }
            if self.channels == 1 {
                frame[0] = convert(((mixed[0] + mixed[1]) * 0.5).clamp(-1.0, 1.0));
            } else {
                frame[0] = convert(mixed[0].clamp(-1.0, 1.0));
                frame[1] = convert(mixed[1].clamp(-1.0, 1.0));
                for sample in frame.iter_mut().skip(2) {
                    *sample = convert(0.0);
                }
            }
        }
    }
}
pub type DeviceList = Vec<(String, String)>;
pub fn devices() -> (DeviceList, DeviceList) {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map(|available_devices| {
            available_devices
                .filter_map(|device| Some((device.id().ok()?.to_string(), device.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|available_devices| {
            available_devices
                .filter_map(|device| Some((device.id().ok()?.to_string(), device.to_string())))
                .collect()
        })
        .unwrap_or_default();
    (inputs, outputs)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_mute_preserves_voice_and_screen_output() {
        let channels = [
            ("voice", 0.2),
            ("screen:friend", 0.1),
            ("__ring", 0.3),
            ("__activity", 0.3),
        ]
        .map(|(key, value)| {
            (
                key.to_owned(),
                PlaybackChannel {
                    samples: std::iter::repeat_n([value; 2], 64).collect(),
                    gain: if key == "voice" { 2.0 } else { 1.0 },
                    ..Default::default()
                },
            )
        });
        let mixer: Mixer = Arc::new(Mutex::new(HashMap::from(channels)));
        set_notification_gains(&mut mixer.lock().unwrap(), 0);
        let mut playback = OutputMixer {
            enabled: Arc::new(AtomicBool::new(true)),
            mixer: mixer.clone(),
            deafened: Arc::new(AtomicBool::new(false)),
            output_rate: VOICE_SAMPLE_RATE,
            channels: 2,
        };
        let mut output = [0.0; 16];
        playback.render_output(&mut output, |sample| sample);
        assert!(output.iter().all(|sample| (*sample - 0.5).abs() < 1e-6));
        set_notification_gains(&mut mixer.lock().unwrap(), 200);
        let channels = mixer.lock().unwrap();
        assert_eq!(channels["voice"].gain, 2.0);
        assert_eq!(channels["screen:friend"].gain, 1.0);
        assert_eq!(channels["__ring"].gain, 1.0);
    }
    #[test]
    fn output_mixer_drains_voice_buffer_in_order_and_mute_clears_it() {
        let mut buffer = crate::voice_buffer::VoiceBuffer::default();
        let mut encoder = voice_codec::VoiceEncoder::new().unwrap();
        let mut reference_decoder = voice_codec::VoiceDecoder::new().unwrap();
        let start = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let packets = [0u64, 1].map(|sequence| {
            let input = std::array::from_fn::<_, VOICE_SAMPLES_PER_PACKET, _>(|index| {
                (16_000.0 * (index as f32 * (0.2 + sequence as f32 * 0.1)).sin()) as i16
            });
            let packet = encoder
                .encode(
                    voice_codec::VoiceHeader {
                        session: 1,
                        sequence,
                    },
                    &input,
                )
                .unwrap();
            voice_codec::parse_packet(&packet).unwrap().1
        });
        buffer.insert(1, packets[1].clone(), start);
        buffer.insert(
            0,
            packets[0].clone(),
            start + std::time::Duration::from_millis(20),
        );
        let mixer: Mixer = Arc::new(Mutex::new(HashMap::from([(
            "friend".into(),
            PlaybackChannel {
                voice_playback: Some(VoicePlayback {
                    buffer,
                    decoder: voice_codec::VoiceDecoder::new().unwrap(),
                }),
                ..Default::default()
            },
        )])));
        let mut playback = OutputMixer {
            enabled: Arc::new(AtomicBool::new(true)),
            mixer: mixer.clone(),
            deafened: Arc::new(AtomicBool::new(false)),
            output_rate: VOICE_SAMPLE_RATE,
            channels: 2,
        };
        let mut output = vec![0.0; VOICE_SAMPLES_PER_PACKET * 2];
        // A suspended output must not consume the queue shared with its replacement.
        playback.enabled.store(false, Ordering::Relaxed);
        playback.render_output(&mut output, |sample| sample);
        assert!(output.iter().all(|sample| *sample == 0.0));
        playback.enabled.store(true, Ordering::Relaxed);
        for (sequence, packet) in packets.iter().enumerate() {
            let expected = reference_decoder.decode(sequence as u64, Some(packet));
            playback.render_output(&mut output, |sample| sample);
            for (frame, sample) in output.as_chunks::<2>().0.iter().zip(expected) {
                assert_eq!(*frame, [sample.clamp(-1.0, 1.0); 2]);
            }
        }
        mixer
            .lock()
            .unwrap()
            .get_mut("friend")
            .unwrap()
            .set_gain(0.0);
        playback.render_output(&mut output, |sample| sample);
        assert!(output.iter().all(|sample| *sample == 0.0));
        assert!(mixer.lock().unwrap()["friend"].voice_playback.is_none());
    }

    #[test]
    fn a_device_switch_rejects_late_packets_from_retired_voice_sessions() {
        let mut playback = PlaybackChannel::default();
        assert!(playback.accepts_voice_session(9));
        assert!(playback.accepts_voice_session(3));
        assert!(!playback.accepts_voice_session(9));
        assert!(playback.accepts_voice_session(3));
        assert_eq!(playback.session, Some(3));
    }
    #[test]
    #[ignore = "Opt-in local hardware switching; microphone packets stay in memory, no network"]
    fn live_devices_switch_and_invalid_choices_preserve_working_streams() -> Result<()> {
        anyhow::ensure!(
            std::env::var("CAMPFIRE_TEST_MICROPHONE").as_deref() == Ok("1"),
            "Set CAMPFIRE_TEST_MICROPHONE=1 to explicitly enable microphone capture"
        );
        let host = cpal::default_host();
        let input_id = host
            .default_input_device()
            .context("No input")?
            .id()?
            .to_string();
        let output_id = host
            .default_output_device()
            .context("No output")?
            .id()?
            .to_string();
        let mut audio = Audio::open("")?;
        let original_mixer = audio.mixer.clone();
        audio.mixer.lock().unwrap().insert(
            "friend".into(),
            PlaybackChannel {
                gain: 1.75,
                ..Default::default()
            },
        );
        audio.input_gain.store(1.5f32.to_bits(), Ordering::Relaxed);
        audio.deafened.store(true, Ordering::Relaxed);
        audio.change_output(&output_id)?;
        assert_eq!(audio.output_device_id(), output_id);
        assert!(audio.change_output("invalid-device-id").is_err());
        assert_eq!(audio.output_device_id(), output_id);
        assert!(audio.output.enabled.load(Ordering::Relaxed));
        audio.change_output("")?;
        assert!(Arc::ptr_eq(&audio.mixer, &original_mixer));
        assert_eq!(audio.mixer.lock().unwrap()["friend"].gain, 1.75);
        assert!(audio.deafened.load(Ordering::Relaxed));
        assert!(audio.muted.load(Ordering::Relaxed));
        audio.deafened.store(false, Ordering::Relaxed);

        let (sender, mut receiver) = mpsc::channel(64);
        audio.microphone(sender.clone(), "", true)?;
        assert!(audio.muted.load(Ordering::Relaxed));
        audio.muted.store(false, Ordering::Relaxed);
        let receive_session = |receiver: &mut mpsc::Receiver<Bytes>| -> Result<u64> {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                if let Ok(packet) = receiver.try_recv() {
                    let (header, payload) = voice_codec::parse_packet(&packet)
                        .context("Expected an Opus voice packet")?;
                    assert_eq!(
                        opus_codec::packet_sample_count(&payload, opus_codec::SampleRate::Hz16000)?,
                        VOICE_SAMPLES_PER_PACKET
                    );
                    return Ok(header.session);
                }
                anyhow::ensure!(std::time::Instant::now() < deadline, "Capture stalled");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let original_session = receive_session(&mut receiver)?;
        audio.microphone(sender.clone(), &input_id, true)?;
        assert!(!audio.muted.load(Ordering::Relaxed));
        while receiver.try_recv().is_ok() {}
        let replacement_session = receive_session(&mut receiver)?;
        assert_ne!(replacement_session, original_session);
        assert!(
            audio
                .microphone(sender.clone(), "invalid-device-id", true)
                .is_err()
        );
        assert_eq!(audio.input_device_id(), Some(input_id.as_str()));
        assert!(!audio.muted.load(Ordering::Relaxed));
        while receiver.try_recv().is_ok() {}
        assert_eq!(receive_session(&mut receiver)?, replacement_session);
        audio.microphone(sender.clone(), "", true)?;
        assert_eq!(audio.input_device_id(), Some(""));
        assert_eq!(
            f32::from_bits(audio.input_gain.load(Ordering::Relaxed)),
            1.5
        );
        audio.muted.store(true, Ordering::Relaxed);
        audio.microphone(sender, "", false)?;
        assert!(audio.input_device_id().is_none());
        Ok(())
    }

    #[test]
    fn friends_can_be_amplified_independently_and_muted_immediately() {
        let mixer: Mixer = Arc::new(Mutex::new(HashMap::new()));
        for (peer, gain) in [("alice", 2.0), ("bob", 0.5)] {
            let mut channel = PlaybackChannel {
                samples: std::iter::repeat_n([0.125; 2], 320).collect(),
                ..Default::default()
            };
            channel.set_gain(gain);
            mixer.lock().unwrap().insert(peer.into(), channel);
        }
        let mut output = OutputMixer {
            enabled: Arc::new(AtomicBool::new(true)),
            mixer: mixer.clone(),
            deafened: Arc::new(AtomicBool::new(false)),
            output_rate: VOICE_SAMPLE_RATE,
            channels: 2,
        };
        let mut frame = [0.0; 2];
        output.render_output(&mut frame, |sample| sample);
        assert_eq!(frame, [0.3125; 2]);
        mixer
            .lock()
            .unwrap()
            .get_mut("alice")
            .unwrap()
            .set_gain(0.0);
        output.render_output(&mut frame, |sample| sample);
        assert_eq!(frame, [0.0625; 2]);
        assert_eq!(mixer.lock().unwrap()["bob"].gain, 0.5);
    }
    #[test]
    fn voice_activation_filters_packets_and_mute_clears_the_release_tail() {
        let (sender, mut receiver) = mpsc::channel(8);
        let preferences = crate::voice_activation::VoiceActivation {
            enabled: true,
            threshold_decibels: -20,
            release_milliseconds: 40,
        };
        let mut capture = MicrophonePacketizer {
            phase: 0,
            rate: VOICE_SAMPLE_RATE,
            channels: 1,
            pending: Vec::new(),
            sequence: 0,
            session: 123,
            encoder: voice_codec::VoiceEncoder::new().unwrap(),
            sender,
            muted: Arc::new(AtomicBool::new(false)),
            deafened: Arc::new(AtomicBool::new(false)),
            level: Arc::new(AtomicU32::new(0)),
            input_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            voice_activation: Arc::new(AtomicU32::new(preferences.encode())),
            activation_gate: crate::voice_activation::ActivationGate::default(),
            transmitting: Arc::new(AtomicBool::new(false)),
            input_clipped: Arc::new(AtomicBool::new(false)),
        };
        capture.packetize_input(&[0.01; 320], |sample| sample);
        assert!(receiver.try_recv().is_err());
        assert!(!capture.transmitting.load(Ordering::Relaxed));
        assert!(capture.level.load(Ordering::Relaxed) != 0);
        capture.packetize_input(&[0.5; 320], |sample| sample);
        let packet = receiver.try_recv().unwrap();
        assert_eq!(
            voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
            0
        );
        for expected_sequence in [1, 2] {
            capture.packetize_input(&[0.01; 320], |sample| sample);
            let packet = receiver.try_recv().unwrap();
            assert_eq!(
                voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
                expected_sequence
            );
        }
        capture.packetize_input(&[0.01; 320], |sample| sample);
        assert!(receiver.try_recv().is_err());
        capture.packetize_input(&[0.5; 320], |sample| sample);
        assert!(receiver.try_recv().is_ok());
        capture.packetize_input(&[0.5; 160], |sample| sample);
        capture.muted.store(true, Ordering::Relaxed);
        capture.packetize_input(&[0.5; 320], |sample| sample);
        capture.muted.store(false, Ordering::Relaxed);
        capture.packetize_input(&[0.01; 320], |sample| sample);
        assert!(receiver.try_recv().is_err());
        assert!(!capture.transmitting.load(Ordering::Relaxed));
        capture.voice_activation.store(
            crate::voice_activation::VoiceActivation::default().encode(),
            Ordering::Relaxed,
        );
        capture.packetize_input(&[0.01; 320], |sample| sample);
        assert!(voice_codec::VoiceHeader::parse(&receiver.try_recv().unwrap()).is_some());
    }

    #[test]
    fn capture_resampling_gain_clipping_and_mute_preserve_packet_format() {
        let (sender, mut receiver) = mpsc::channel(8);
        let muted = Arc::new(AtomicBool::new(false));
        let mut capture = MicrophonePacketizer {
            phase: 0,
            rate: 48_000,
            channels: 2,
            pending: vec![],
            sequence: 0,
            session: 123,
            encoder: voice_codec::VoiceEncoder::new().unwrap(),
            sender,
            muted: muted.clone(),
            deafened: Arc::new(AtomicBool::new(false)),
            level: Arc::new(AtomicU32::new(0)),
            input_gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            voice_activation: Arc::new(AtomicU32::new(
                crate::voice_activation::VoiceActivation::default().encode(),
            )),
            activation_gate: crate::voice_activation::ActivationGate::default(),
            transmitting: Arc::new(AtomicBool::new(false)),
            input_clipped: Arc::new(AtomicBool::new(false)),
        };
        capture.packetize_input(&vec![0.5f32; 1920], |sample| sample);
        let packet = receiver.try_recv().unwrap();
        let (header, payload) = voice_codec::parse_packet(&packet).unwrap();
        assert_eq!(header.sequence, 0);
        assert_eq!(
            opus_codec::packet_sample_count(&payload, opus_codec::SampleRate::Hz16000).unwrap(),
            VOICE_SAMPLES_PER_PACKET
        );
        assert_eq!(f32::from_bits(capture.level.load(Ordering::Relaxed)), 0.5);
        capture
            .input_gain
            .store(2.0f32.to_bits(), Ordering::Relaxed);
        capture.packetize_input(&vec![0.75; 1920], |sample| sample);
        let packet = receiver.try_recv().unwrap();
        assert_eq!(
            voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
            1
        );
        assert!(capture.input_clipped.swap(false, Ordering::Relaxed));
        assert_eq!(f32::from_bits(capture.level.load(Ordering::Relaxed)), 1.5);
        capture
            .input_gain
            .store(0.0f32.to_bits(), Ordering::Relaxed);
        capture.packetize_input(&vec![0.75; 1920], |sample| sample);
        let packet = receiver.try_recv().unwrap();
        assert_eq!(
            voice_codec::VoiceHeader::parse(&packet).unwrap().sequence,
            2
        );
        assert!(!capture.input_clipped.load(Ordering::Relaxed));
        assert_eq!(capture.level.load(Ordering::Relaxed), 0);
        muted.store(true, Ordering::Relaxed);
        capture.packetize_input(&vec![0.5; 1920], |sample| sample);
        assert!(receiver.try_recv().is_err());
    }
    #[test]
    fn stream_volume_is_independent_of_voice() {
        let mixer: Mixer = Arc::new(Mutex::new(HashMap::new()));
        for (key, gain, rate) in [("voice", 1.0, 16_000), ("screen:friend", 0.0, 48_000)] {
            mixer.lock().unwrap().insert(
                key.into(),
                PlaybackChannel {
                    samples: std::iter::repeat_n([0.25, 0.5], 960).collect(),
                    gain,
                    rate,
                    ..Default::default()
                },
            );
        }
        let deafened = Arc::new(AtomicBool::new(false));
        let mut playback = OutputMixer {
            enabled: Arc::new(AtomicBool::new(true)),
            mixer: mixer.clone(),
            deafened: deafened.clone(),
            output_rate: 16_000,
            channels: 2,
        };
        let mut output = vec![0.0; 16];
        playback.render_output(&mut output, |sample| sample);
        assert_eq!(output[0], 0.25);
        assert_eq!(output[1], 0.5);
        mixer.lock().unwrap().get_mut("screen:friend").unwrap().gain = 1.0;
        playback.render_output(&mut output, |sample| sample);
        assert_eq!(output[0], 0.5);
        assert_eq!(output[1], 1.0);
        deafened.store(true, Ordering::Relaxed);
        playback.render_output(&mut output, |sample| sample);
        assert!(output.iter().all(|&sample| sample == 0.0));
    }
}
