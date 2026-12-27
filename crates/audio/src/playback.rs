use crate::voice_codec::{self, SAMPLE_RATE as VOICE_SAMPLE_RATE};
use bytes::Bytes;
use campfire_application::media_statistics::VoicePlayoutStatistics;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{
    Audio,
    screen_audio::{self, ScreenAudioBuffer, ScreenAudioInput, ScreenAudioPacket},
    sounds::{self, ActivitySound},
    voice_output::{VoiceHistory, VoiceOutputRate},
};
pub(super) struct VoicePlayback {
    pub(super) buffer: crate::voice_buffer::VoiceBuffer,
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
    pub(super) voice_source: Option<Arc<AtomicBool>>,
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
            voice_source: None,
            voice_playback: None,
            screen_playback: None,
        }
    }
}
impl PlaybackChannel {
    fn voice_source_active(&self) -> Option<bool> {
        self.voice_source
            .as_ref()
            .map(|source| source.load(Ordering::Acquire))
    }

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
            let (first, packet) = if self
                .session
                .is_some_and(|session| session != packet.session)
            {
                if self.retired_sessions.contains(&packet.session) {
                    continue;
                }
                let screen = self.screen_playback.as_mut().unwrap();
                let Some((first, next)) = screen.buffer.confirm_switch(packet) else {
                    continue;
                };
                (Some(first), next)
            } else {
                (None, packet)
            };
            if self.accepts_session(packet.session) {
                let buffer = &mut self.screen_playback.as_mut().unwrap().buffer;
                if let Some(first) = first {
                    buffer.insert(first);
                }
                buffer.insert(packet);
            }
        }
    }

    // Process a whole slice from one source before advancing to the next.
    // The sample order per output frame stays identical to the mixer order.
    fn mix_into(&mut self, mixed: &mut [[f32; 2]], rate: &VoiceOutputRate, now: Instant) {
        if self.rate == rate.hertz && self.phase == 0.0 {
            self.mix_native(mixed, now);
            return;
        }
        let step = f64::from(self.rate) / f64::from(rate.hertz);
        let mut waiting = false;
        for frame in mixed {
            self.phase += step;
            while self.phase >= 1.0 {
                self.phase -= 1.0;
                if self.samples.is_empty() && !waiting {
                    self.refill(now);
                    // The inbox and timestamp are fixed for this callback. Screen
                    // audio, on the other hand, counts individual preroll samples.
                    waiting = self.samples.is_empty() && self.screen_playback.is_none();
                }
                self.current = self.samples.pop_front().unwrap_or([0.0; 2]);
                if let Some(playback) = &mut self.voice_playback {
                    playback.history.push(self.current[0]);
                }
            }
            let current = match &self.voice_playback {
                Some(playback) => [rate.sample(&playback.history, self.current[0], self.phase); 2],
                None => self.current,
            };
            frame[0] += current[0] * self.gain;
            frame[1] += current[1] * self.gain;
        }
    }

    fn mix_native(&mut self, mut mixed: &mut [[f32; 2]], now: Instant) {
        while !mixed.is_empty() {
            if self.samples.is_empty() {
                self.refill(now);
            }
            if self.samples.is_empty() {
                self.current = [0.0; 2];
                if self.screen_playback.is_some() {
                    mixed = &mut mixed[1..];
                    continue;
                }
                if let Some(playback) = &mut self.voice_playback {
                    playback.history.push_silence(mixed.len());
                }
                return;
            }
            let samples = self.samples.as_slices().0;
            let count = samples.len().min(mixed.len());
            let samples = &samples[..count];
            self.current = samples[count - 1];
            if let Some(playback) = &mut self.voice_playback {
                playback.history.push_tail(samples);
            }
            let (block, tail) = mixed.split_at_mut(count);
            for (frame, sample) in block.iter_mut().zip(samples) {
                frame[0] += sample[0] * self.gain;
                frame[1] += sample[1] * self.gain;
            }
            self.samples.drain(..count);
            mixed = tail;
        }
    }

    fn refill(&mut self, now: Instant) {
        if let Some(playback) = &mut self.voice_playback
            && let Some(frame) = playback.buffer.pop_packet(now)
        {
            #[cfg(feature = "test-support")]
            if let Some(session) = self.session {
                crate::trace_voice(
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
            let mut samples = playback
                .decoder
                .decode(frame.sequence, frame.payload.as_deref());
            let length = playback
                .buffer
                .shorten_decoded(&mut samples, frame.payload.is_some());
            self.samples
                .extend(samples[..length].iter().map(|&value| [value; 2]));
        }
        if self.samples.is_empty()
            && let Some(screen) = &mut self.screen_playback
        {
            let retired = screen.buffer.select_start(&mut self.session);
            screen.buffer.fill(&mut self.samples);
            if let Some(session) = retired {
                self.retire_session(session);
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
            self.retire_session(previous);
        }
        self.clear_decoded_media();
        self.session = Some(session);
        true
    }

    fn retire_session(&mut self, session: u64) {
        const RETIRED_SESSION_LIMIT: usize = 8;
        if self.retired_sessions.len() == RETIRED_SESSION_LIMIT {
            self.retired_sessions.pop_front();
        }
        self.retired_sessions.push_back(session);
    }

    fn clear_decoded_media(&mut self) {
        self.samples.clear();
        self.current = [0.0; 2];
        self.voice_playback = None;
        if let Some(screen) = &mut self.screen_playback {
            screen.buffer = ScreenAudioBuffer::default();
        }
        self.phase = 0.0;
    }
}
pub(super) type Mixer = Arc<Mutex<HashMap<String, PlaybackChannel>>>;
type VoiceStatistics = HashMap<String, VoicePlayoutStatistics>;

#[derive(Default)]
pub(super) struct MixerControl {
    pub(super) commands: Mutex<VecDeque<PlaybackChange>>,
    statistics: Mutex<Option<(Instant, VoiceStatistics)>>,
    discard_media: AtomicBool,
}

pub(super) enum PlaybackChange {
    WatchScreen(String, Arc<ScreenAudioInput>, f32),
    UnwatchScreen(String),
    ScreenGain(String, f32),
    VoiceGain(String, u16),
    RemovePeer(String),
    ResetVoice,
    RetainVoice(HashSet<String>),
    Notification(&'static str, Vec<[f32; 2]>, u16),
    StopNotification(&'static str),
    NotificationVolume(u16),
}

impl MixerControl {
    pub(super) fn push(&self, change: PlaybackChange) {
        let mut pending = self
            .commands
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        Self::enqueue(&mut pending, change);
    }

    fn enqueue(pending: &mut VecDeque<PlaybackChange>, change: PlaybackChange) {
        use PlaybackChange::*;
        // Output can be temporarily unavailable. Keep only the last clip per
        // sound and the latest slider value. A mute transition must still flush
        // the old samples even if the user unmutes before the next callback.
        match &change {
            Notification(name, ..) | StopNotification(name) => pending.retain(|old| {
                !matches!(old, Notification(previous, ..) | StopNotification(previous) if name == previous)
            }),
            NotificationVolume(_) => pending.retain(|old| !matches!(old, NotificationVolume(_))),
            VoiceGain(peer, gain) => pending.retain(|old| {
                !matches!(old, VoiceGain(other, previous) if peer == other && (*gain == 0 || *previous != 0))
            }),
            ScreenGain(peer, gain) => pending.retain(|old| {
                !matches!(old, ScreenGain(other, previous) if peer == other && (*gain == 0.0 || *previous != 0.0))
            }),
            UnwatchScreen(peer) | RemovePeer(peer) => pending.retain(|old| {
                !matches!(old, WatchScreen(other, ..) | ScreenGain(other, _) | UnwatchScreen(other) if peer == other)
                    && !(matches!(change, RemovePeer(_)) && matches!(old, VoiceGain(other, _) | RemovePeer(other) if peer == other))
            }),
            ResetVoice => pending.retain(|old| !matches!(old, ResetVoice)),
            RetainVoice(peers) => {
                // Intersect filters for pre-existing channels. A newer inbox can
                // already have reached the mixer while this queue was busy.
                if let Some(RetainVoice(previous)) = pending.iter_mut().find(|old| matches!(old, RetainVoice(_))) {
                    previous.retain(|peer| peers.contains(peer));
                    return;
                }
            }
            WatchScreen(..) => {}
        }
        pending.push_back(change);
    }

    fn configure_notifications(&self, preferences: campfire_application::notifications::Sounds) {
        let mut pending = self
            .commands
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if !preferences.ringtone || preferences.volume_percent == 0 {
            Self::enqueue(&mut pending, PlaybackChange::StopNotification("__ring"));
        }
        if !preferences.participant_activity || preferences.volume_percent == 0 {
            Self::enqueue(&mut pending, PlaybackChange::StopNotification("__activity"));
        }
        Self::enqueue(
            &mut pending,
            PlaybackChange::NotificationVolume(preferences.volume_percent),
        );
    }

    pub(super) fn start_replacement(
        &self,
        previous_failed: bool,
        voice: &super::voice_inbox::VoiceInbox,
        screens: &Mutex<HashMap<String, Arc<ScreenAudioInput>>>,
        enable: impl FnOnce(),
    ) {
        // Flush before the first audible callback on the new device.
        // A normal device switch has no outage and should preserve playout.
        if previous_failed {
            self.discard_playback(voice, screens);
        }
        enable()
    }

    // Keep an edge separate from the current mute state. A quick mute/unmute
    // may happen entirely between two output callbacks. Only clear packets
    // already queued here, so newly arrived sound survives the next callback.
    pub(super) fn discard_playback(
        &self,
        voice: &super::voice_inbox::VoiceInbox,
        screens: &Mutex<HashMap<String, Arc<ScreenAudioInput>>>,
    ) {
        voice.discard_pending();
        for screen in screens
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
        {
            screen.clear();
        }
        self.discard_media.store(true, Ordering::Release);
    }

    fn apply(&self, channels: &mut HashMap<String, PlaybackChannel>) {
        // A busy volume control must never postpone a requested flush.
        if self.discard_media.load(Ordering::Acquire)
            && self.discard_media.swap(false, Ordering::AcqRel)
        {
            for (name, channel) in channels.iter_mut() {
                if !name.starts_with("__") {
                    channel.clear_decoded_media();
                }
            }
        }
        let Ok(mut pending) = self.commands.try_lock() else {
            // A busy control queue must not let a departed speaker play on.
            channels.retain(|_, channel| channel.voice_source_active() != Some(false));
            return;
        };
        let changes = std::mem::take(&mut *pending);
        drop(pending);
        for change in changes {
            match change {
                PlaybackChange::WatchScreen(peer, input, gain) => {
                    let channel = channels.entry(format!("screen:{peer}")).or_insert_with(|| {
                        PlaybackChannel {
                            rate: screen_audio::SAMPLE_RATE,
                            screen_playback: Some(ScreenPlayback {
                                input,
                                buffer: Default::default(),
                            }),
                            ..Default::default()
                        }
                    });
                    channel.set_gain(gain);
                }
                PlaybackChange::UnwatchScreen(peer) => {
                    channels.remove(&format!("screen:{peer}"));
                }
                PlaybackChange::ScreenGain(peer, gain) => {
                    if let Some(channel) = channels.get_mut(&format!("screen:{peer}")) {
                        channel.set_gain(gain);
                    }
                }
                PlaybackChange::VoiceGain(peer, percent) => {
                    if let Some(channel) = channels.get_mut(&peer) {
                        channel.set_gain(f32::from(percent) / 100.0);
                    }
                }
                PlaybackChange::RemovePeer(peer) => {
                    if channels
                        .get(&peer)
                        .and_then(PlaybackChannel::voice_source_active)
                        != Some(true)
                    {
                        channels.remove(&peer);
                    }
                    channels.remove(&format!("screen:{peer}"));
                }
                PlaybackChange::ResetVoice => reset_voice_channels(channels),
                PlaybackChange::RetainVoice(peers) => retain_voice_channels(channels, &peers),
                PlaybackChange::Notification(name, samples, percent) => {
                    channels.insert(
                        name.into(),
                        PlaybackChannel {
                            samples: samples.into(),
                            gain: f32::from(percent.min(100)) / 100.0,
                            rate: 48_000,
                            ..Default::default()
                        },
                    );
                }
                PlaybackChange::StopNotification(name) => {
                    channels.remove(name);
                }
                PlaybackChange::NotificationVolume(percent) => {
                    set_notification_gains(channels, percent)
                }
            }
        }
    }

    fn publish_statistics(&self, channels: &HashMap<String, PlaybackChannel>, now: Instant) {
        let Ok(mut snapshot) = self.statistics.try_lock() else {
            return;
        };
        if snapshot.as_ref().is_some_and(|(updated, _)| {
            now.saturating_duration_since(*updated) < Duration::from_millis(250)
        }) {
            return;
        }
        let statistics = channels
            .iter()
            .filter_map(|(peer, channel)| {
                let statistics = channel.voice_playback.as_ref()?.buffer.statistics(now)?;
                Some((peer.clone(), statistics))
            })
            .collect();
        *snapshot = Some((now, statistics));
    }

    pub(super) fn voice_statistics(&self, now: Instant) -> Option<VoiceStatistics> {
        let snapshot = self.statistics.try_lock().ok()?;
        let (updated, statistics) = snapshot.as_ref()?;
        (now.saturating_duration_since(*updated) < Duration::from_secs(1))
            .then(|| statistics.clone())
    }
}
pub(super) fn retain_voice_channels(
    channels: &mut HashMap<String, PlaybackChannel>,
    peers: &HashSet<String>,
) {
    channels.retain(|name, channel| {
        name.starts_with("screen:")
            || name.starts_with("__")
            || channel
                .voice_source_active()
                .unwrap_or_else(|| peers.contains(name))
    });
}

pub(super) fn reset_voice_channels(channels: &mut HashMap<String, PlaybackChannel>) {
    for (name, channel) in channels {
        if !name.starts_with("screen:")
            && !name.starts_with("__")
            && channel.voice_source_active() != Some(true)
        {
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
        if let Some(channel) = channels.get_mut(key) {
            channel.set_gain(gain);
        }
    }
}
pub(super) struct OutputMixer {
    pub(super) limiter: super::limiter::PeakLimiter,
    pub(super) enabled: Arc<AtomicBool>,
    pub(super) mixer: Mixer,
    pub(super) control: Arc<MixerControl>,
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
        if self.channels == 0 || !self.enabled.load(Ordering::Acquire) {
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
        let deafened = self.deafened.load(Ordering::Acquire);
        self.control.apply(&mut voices);
        self.voice_inbox
            .drain(&mut voices, &mut self.pending_voice_batch, deafened);
        for channel in voices.values_mut() {
            channel.drain_screen_audio(&mut self.pending_screen_batch, deafened);
        }
        let now = Instant::now();
        // Keep scratch space bounded even for drivers with very large callbacks.
        const MIX_FRAMES: usize = 480;
        for data in data.chunks_mut(MIX_FRAMES * self.channels) {
            let mut block = [[0.0f32; 2]; MIX_FRAMES];
            let output = &mut block[..data.len() / self.channels];
            for channel in voices.values_mut() {
                channel.mix_into(output, &self.output_rate, now);
            }
            let mut frames = data.chunks_exact_mut(self.channels);
            for (frame, &mixed) in frames.by_ref().zip(output.iter()) {
                let mixed = if deafened { [0.0; 2] } else { mixed };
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
            frames.into_remainder().fill(convert(0.0));
        }
        self.control.publish_statistics(&voices, now);
        for channel in voices.values() {
            if let Some(screen) = &channel.screen_playback {
                screen.input.publish_statistics(&screen.buffer);
            }
        }
    }
}
impl Audio {
    pub fn screen_audio_statistics(
        &self,
        peer: &str,
    ) -> Option<campfire_application::media_statistics::ScreenAudioStatistics> {
        self.screen_inputs.try_lock().ok()?.get(peer)?.statistics()
    }

    pub fn receive_with_volume(&self, peer: String, packet: &Bytes, volume_percent: u16) {
        let generation = self.voice_inbox.generation();
        if self.deafened.load(Ordering::Acquire) {
            return;
        }
        self.voice_inbox
            .receive_in_generation(peer, packet, volume_percent, generation);
    }
    pub fn watch_screen_audio(&self, peer: &str, volume: f32) -> Weak<ScreenAudioInput> {
        let mut inputs = self.screen_inputs.lock().unwrap();
        let input = inputs
            .entry(peer.to_owned())
            .or_insert_with(|| Arc::new(ScreenAudioInput::new(self.deafened.clone())));
        self.playback_control.push(PlaybackChange::WatchScreen(
            peer.to_owned(),
            input.clone(),
            volume,
        ));
        Arc::downgrade(input)
    }
    pub fn unwatch_screen_audio(&self, peer: &str) {
        let mut inputs = self.screen_inputs.lock().unwrap();
        inputs.remove(peer);
        self.playback_control
            .push(PlaybackChange::UnwatchScreen(peer.to_owned()));
    }
    pub fn stream_volume(&self, peer: &str, volume: f32) {
        self.playback_control
            .push(PlaybackChange::ScreenGain(peer.to_owned(), volume));
    }
    pub fn voice_volume(&self, peer: &str, volume_percent: u16) {
        let mut volumes = self
            .voice_volumes
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        volumes.insert(peer.to_owned(), volume_percent.min(200));
        self.voice_inbox.update_pending_volume(peer, volume_percent);
        self.playback_control.push(PlaybackChange::VoiceGain(
            peer.to_owned(),
            volume_percent.min(200),
        ));
    }
    pub fn remove_peer(&self, peer: &str) {
        let mut inputs = self.screen_inputs.lock().unwrap();
        inputs.remove(peer);
        self.voice_inbox.remove_peer(peer);
        self.playback_control
            .push(PlaybackChange::RemovePeer(peer.to_owned()));
    }
    /// Drop departed voice decoders and revoke queued packets, keeping watched
    /// screen audio and notification sounds on the same output device.
    pub fn retain_voice_peers(&self, peers: &[String]) {
        let peers = peers.iter().cloned().collect();
        self.voice_inbox.retain_peers(&peers);
        self.playback_control
            .push(PlaybackChange::RetainVoice(peers));
    }

    pub fn clear_voice_playback(&self) {
        self.voice_inbox.reset();
        self.playback_control.push(PlaybackChange::ResetVoice);
    }
    pub fn ringtone(&self, volume_percent: u16) {
        self.play_notification("__ring", sounds::ringtone_samples(), volume_percent);
    }

    pub fn stop_ringtone(&self) {
        self.playback_control
            .push(PlaybackChange::StopNotification("__ring"));
    }
    pub fn participant_sound(&self, kind: ActivitySound, volume_percent: u16) {
        self.play_notification("__activity", sounds::activity_samples(kind), volume_percent);
    }

    pub fn play_attention_sound(
        &self,
        sound: campfire_application::notifications::Sound,
        volume_percent: u16,
    ) {
        use campfire_application::notifications::Sound;
        match sound {
            Sound::Participant => self.participant_sound(ActivitySound::Joined, volume_percent),
            Sound::Ringtone => self.ringtone(volume_percent),
        }
    }

    fn play_notification(
        &self,
        channel: &'static str,
        samples: Vec<[f32; 2]>,
        volume_percent: u16,
    ) {
        if volume_percent == 0 {
            self.playback_control
                .push(PlaybackChange::StopNotification(channel));
            return;
        }
        self.playback_control.push(PlaybackChange::Notification(
            channel,
            samples,
            volume_percent,
        ));
    }
    pub fn configure_notification_sounds(
        &self,
        preferences: campfire_application::notifications::Sounds,
    ) {
        self.playback_control.configure_notifications(preferences);
    }
}

#[cfg(test)]
mod tests;
