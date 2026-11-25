use crate::media::voice_codec::{self, SAMPLE_RATE as VOICE_SAMPLE_RATE};
use bytes::Bytes;

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use super::{
    Audio,
    screen_audio::{self, ScreenAudioBuffer, ScreenAudioInput, ScreenAudioPacket},
    voice_output::{VoiceHistory, VoiceOutputRate},
};
pub(super) struct VoicePlayback {
    pub(super) buffer: crate::media::voice_buffer::VoiceBuffer,
    pub(super) decoder: voice_codec::VoiceDecoder,
    pub(super) history: VoiceHistory,
}

pub(super) struct PlaybackChannel {
    pub(super) samples: VecDeque<[f32; 2]>,
    pub(super) current: [f32; 2],
    pub(super) session: Option<u64>,
    pub(super) retired_sessions: VecDeque<u64>,
    pub(super) phase: f64,
    pub(super) rate: u32,
    pub(super) gain: f32,
    pub(super) voice_playback: Option<VoicePlayback>,
    pub(super) screen_playback: Option<ScreenPlayback>,
}

pub(super) struct ScreenPlayback {
    pub(super) input: Arc<ScreenAudioInput>,
    pub(super) buffer: ScreenAudioBuffer,
}
impl Default for PlaybackChannel {
    fn default() -> Self {
        Self {
            samples: VecDeque::new(),
            current: [0.0; 2],
            session: None,
            retired_sessions: VecDeque::new(),
            phase: 0.0,
            rate: VOICE_SAMPLE_RATE,
            gain: 1.0,
            voice_playback: None,
            screen_playback: None,
        }
    }
}
impl PlaybackChannel {
    pub(super) fn set_gain(&mut self, gain: f32) {
        let was_muted = self.gain == 0.0;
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
        if was_muted != (self.gain == 0.0)
            && let Some(screen) = &mut self.screen_playback
        {
            screen.input.clear();
            screen.buffer = ScreenAudioBuffer::default();
        }
    }

    fn drain_screen_audio(&mut self, batch: &mut VecDeque<ScreenAudioPacket>, deafened: bool) {
        let Some(screen) = &mut self.screen_playback else {
            return;
        };
        screen.input.take(batch);
        if deafened || self.gain == 0.0 {
            batch.clear();
            self.samples.clear();
            self.current = [0.0; 2];
            screen.buffer = ScreenAudioBuffer::default();
            return;
        }
        for packet in batch.drain(..) {
            if self.accepts_session(packet.session) {
                self.screen_playback.as_mut().unwrap().buffer.insert(packet);
            }
        }
    }

    pub(super) fn accepts_session(&mut self, session: u64) -> bool {
        if self.session == Some(session) {
            return true;
        }
        if self.retired_sessions.contains(&session) {
            return false;
        }
        if let Some(previous) = self.session {
            const RETIRED_SESSION_LIMIT: usize = 8;
            if self.retired_sessions.len() == RETIRED_SESSION_LIMIT {
                self.retired_sessions.pop_front();
            }
            self.retired_sessions.push_back(previous);
        }
        self.samples.clear();
        self.current = [0.0; 2];
        self.voice_playback = None;
        if let Some(screen) = &mut self.screen_playback {
            screen.buffer = ScreenAudioBuffer::default();
        }
        self.phase = 0.0;
        self.session = Some(session);
        true
    }
}
pub(super) type Mixer = Arc<Mutex<HashMap<String, PlaybackChannel>>>;
pub(super) fn reset_voice_channels(channels: &mut HashMap<String, PlaybackChannel>) {
    for (name, channel) in channels {
        if !name.starts_with("screen:") && !name.starts_with("__") {
            *channel = PlaybackChannel {
                gain: channel.gain,
                ..Default::default()
            };
        }
    }
}
pub(super) fn set_notification_gains(
    channels: &mut HashMap<String, PlaybackChannel>,
    volume_percent: u16,
) {
    let gain = f32::from(volume_percent.min(100)) / 100.0;
    for key in ["__ring", "__activity"] {
        channels.entry(key.into()).or_default().set_gain(gain);
    }
}
pub(super) struct OutputMixer {
    pub(super) limiter: super::limiter::PeakLimiter,
    pub(super) enabled: Arc<AtomicBool>,
    pub(super) mixer: Mixer,
    pub(super) voice_inbox: super::voice_inbox::VoiceInbox,
    pub(super) pending_voice_batch: VecDeque<super::voice_inbox::ReceivedVoice>,
    pub(super) pending_screen_batch: VecDeque<ScreenAudioPacket>,
    pub(super) deafened: Arc<AtomicBool>,
    pub(super) output_rate: VoiceOutputRate,
    pub(super) channels: usize,
    pub(super) echo_render: Option<super::echo::EchoRender>,
}

impl OutputMixer {
    pub(super) fn render_output<T: Copy>(
        &mut self,
        data: &mut [T],
        playback_delay_ms: i32,
        convert: impl Fn(f32) -> T,
    ) {
        if !self.enabled.load(Ordering::Relaxed) {
            self.limiter.reset();
            data.fill(convert(0.0));
            return;
        }
        let mut echo_render = self
            .echo_render
            .as_mut()
            .and_then(|reference| reference.active().then_some(reference));
        let Ok(mut voices) = self.mixer.try_lock() else {
            data.fill(convert(0.0));
            if let Some(reference) = &mut echo_render {
                for _ in 0..data.len() / self.channels {
                    reference.push(0.0, playback_delay_ms);
                }
            }
            return;
        };
        let deafened = self.deafened.load(Ordering::Relaxed);
        self.voice_inbox
            .drain(&mut voices, &mut self.pending_voice_batch, deafened);
        for channel in voices.values_mut() {
            channel.drain_screen_audio(&mut self.pending_screen_batch, deafened);
        }
        let now = std::time::Instant::now();
        for frame in data.chunks_exact_mut(self.channels) {
            let mut mixed = [0.0f32; 2];
            for voice in voices.values_mut() {
                voice.phase += f64::from(voice.rate) / f64::from(self.output_rate.hertz);
                while voice.phase >= 1.0 {
                    voice.phase -= 1.0;
                    if voice.samples.is_empty()
                        && let Some(playback) = &mut voice.voice_playback
                        && let Some(frame) = playback.buffer.pop_packet(now)
                    {
                        #[cfg(test)]
                        if let Some(session) = voice.session {
                            crate::voice_timing_fixture::record(
                                voice_codec::VoiceHeader {
                                    session,
                                    sequence: frame.sequence,
                                },
                                if frame.payload.is_some() {
                                    "played"
                                } else {
                                    "concealed"
                                },
                            );
                        }
                        let samples = playback
                            .decoder
                            .decode(frame.sequence, frame.payload.as_deref());
                        voice
                            .samples
                            .extend(samples.into_iter().map(|value| [value; 2]));
                    }
                    if voice.samples.is_empty()
                        && let Some(screen) = &mut voice.screen_playback
                    {
                        screen.buffer.fill(&mut voice.samples);
                    }
                    voice.current = voice.samples.pop_front().unwrap_or([0.0; 2]);
                    if let Some(playback) = &mut voice.voice_playback {
                        playback.history.push(voice.current[0]);
                    }
                }
                let current = match &voice.voice_playback {
                    Some(playback) => {
                        [self.output_rate
                            .sample(&playback.history, voice.current[0], voice.phase);
                            2]
                    }
                    None => voice.current,
                };
                mixed[0] += current[0] * voice.gain;
                mixed[1] += current[1] * voice.gain;
            }
            if deafened {
                mixed = [0.0; 2];
            }
            let mixed = self.limiter.stereo(mixed);
            let reference_sample;
            if self.channels == 1 {
                reference_sample = ((mixed[0] + mixed[1]) * 0.5).clamp(-1.0, 1.0);
                frame[0] = convert(reference_sample);
            } else {
                let left = mixed[0].clamp(-1.0, 1.0);
                let right = mixed[1].clamp(-1.0, 1.0);
                frame[0] = convert(left);
                frame[1] = convert(right);
                reference_sample = (left + right) * 0.5;
                for sample in frame.iter_mut().skip(2) {
                    *sample = convert(0.0);
                }
            }
            if let Some(reference) = &mut echo_render {
                reference.push(reference_sample, playback_delay_ms);
            }
        }
    }
}
#[allow(
    dead_code,
    reason = "Screen audio, participant volume and notification controls await Iced wiring"
)]
impl Audio {
    pub fn receive_with_volume(&self, peer: String, packet: &Bytes, volume_percent: u16) {
        if self.deafened.load(Ordering::Relaxed) {
            return;
        }
        self.voice_inbox.receive(peer, packet, volume_percent);
    }
    pub(crate) fn watch_screen_audio(&self, peer: &str, volume: f32) -> Weak<ScreenAudioInput> {
        let mut channels = self.mixer.lock().unwrap_or_else(|error| error.into_inner());
        let channel = channels
            .entry(format!("screen:{peer}"))
            .or_insert_with(|| PlaybackChannel {
                rate: screen_audio::SAMPLE_RATE,
                screen_playback: Some(ScreenPlayback {
                    input: Arc::new(ScreenAudioInput::new(self.deafened.clone())),
                    buffer: Default::default(),
                }),
                ..Default::default()
            });
        channel.set_gain(volume);
        Arc::downgrade(&channel.screen_playback.as_ref().unwrap().input)
    }
    pub(crate) fn unwatch_screen_audio(&self, peer: &str) {
        if let Ok(mut channels) = self.mixer.lock() {
            channels.remove(&format!("screen:{peer}"));
        }
    }
    pub fn stream_volume(&self, peer: &str, volume: f32) {
        if let Ok(mut channels) = self.mixer.lock()
            && let Some(channel) = channels.get_mut(&format!("screen:{peer}"))
        {
            channel.set_gain(volume);
        }
    }
    pub fn voice_volume(&self, peer: &str, volume_percent: u16) {
        let mut volumes = self
            .voice_volumes
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        volumes.insert(peer.to_owned(), volume_percent.min(200));
        if let Ok(mut channels) = self.mixer.lock() {
            self.voice_inbox
                .set_peer_volume(&mut channels, peer, volume_percent);
        }
    }
    pub fn remove_peer(&self, peer: &str) {
        if let Ok(mut mixer) = self.mixer.lock() {
            self.voice_inbox.remove_peer(peer);
            mixer.remove(peer);
            mixer.remove(&format!("screen:{peer}"));
        }
    }
    pub fn clear_voice_playback(&self) {
        self.voice_inbox.reset();
        if let Ok(mut mixer) = self.mixer.lock() {
            reset_voice_channels(&mut mixer);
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

    pub(crate) fn play_attention_sound(
        &self,
        sound: campfire_application::notifications::Sound,
        volume_percent: u16,
    ) {
        use campfire_application::notifications::Sound;
        match sound {
            Sound::Participant => self.participant_sound(
                crate::notification_sounds::ActivitySound::Joined,
                volume_percent,
            ),
            Sound::Ringtone => self.ringtone(volume_percent),
        }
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
    pub(crate) fn configure_notification_sounds(
        &self,
        preferences: campfire_application::notifications::Sounds,
    ) {
        if let Ok(mut channels) = self.mixer.lock() {
            set_notification_gains(&mut channels, preferences.volume_percent);
            if !preferences.ringtone {
                channels.remove("__ring");
            }
            if !preferences.participant_activity {
                channels.remove("__activity");
            }
        }
    }
}
