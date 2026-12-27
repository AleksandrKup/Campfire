use super::Controller;
use crate::profile_settings::{self, Settings, persist_preferences};
use campfire_application::{
    room::{RoomError, RoomEvent, VoiceError, VoiceRequest, VoiceState, notice::Notice},
    voice::{
        self, AudioOutput, MAX_PEER_GAIN_PERCENT, PeerGain, PeerGainError, VoiceSession,
        settings::{CaptureEffects, InputProcessing, Preferences, SaveError},
    },
};
use campfire_audio::{Audio, sounds::ActivitySound};
use campfire_domain::voice_channels::VoiceChannel;
use campfire_networking::room::VoiceSubscription;
use campfire_networking::session::RoomConnection;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const SPEAKING_HOLD: Duration = Duration::from_millis(180);

impl Controller {
    pub(super) fn save_peer_voice_gain(
        &mut self,
        identity: campfire_application::session::SessionId,
        gain: PeerGain,
    ) -> Result<PeerGain, PeerGainError> {
        let peer = gain
            .peer
            .parse::<campfire_networking::identity::EndpointId>()
            .map_err(|_| PeerGainError::NotConnected)?;
        self.room
            .as_ref()
            .filter(|session| {
                session.connection.identity() == identity
                    && session.room.is_some()
                    && session.own_id != gain.peer
                    && (self
                        .settings
                        .friends
                        .iter()
                        .any(|friend| friend.room_peer == gain.peer)
                        || session
                            .members
                            .iter()
                            .any(|member| member.address.id == peer))
            })
            .ok_or(PeerGainError::NotConnected)?;
        self.persist_peer_voice_gain(gain)
    }

    pub(super) fn save_friend_voice_gain(
        &mut self,
        gain: PeerGain,
    ) -> Result<PeerGain, PeerGainError> {
        let allowed = self
            .settings
            .friends
            .iter()
            .any(|friend| friend.room_peer == gain.peer)
            && !self.settings.blocks_room_peer(&gain.peer);
        if !allowed {
            return Err(PeerGainError::NotConnected);
        }
        self.persist_peer_voice_gain(gain)
    }

    fn persist_peer_voice_gain(&mut self, mut gain: PeerGain) -> Result<PeerGain, PeerGainError> {
        gain.percent = gain.percent.min(MAX_PEER_GAIN_PERCENT);
        if self
            .settings
            .voice_volumes
            .get(&gain.peer)
            .copied()
            .unwrap_or(100)
            == gain.percent
        {
            return Ok(gain);
        }
        let previous = self
            .settings
            .voice_volumes
            .insert(gain.peer.clone(), gain.percent);
        if let Err(error) = persist_preferences(&self.paths.settings, &self.settings) {
            if let Some(previous) = previous {
                self.settings.voice_volumes.insert(gain.peer, previous);
            } else {
                self.settings.voice_volumes.remove(&gain.peer);
            }
            eprintln!("peer voice gain: {error:#}");
            return Err(PeerGainError::Save);
        }
        if let Some(session) = &self.room {
            session.voice.set_peer_gain(&gain.peer, gain.percent);
        }
        Ok(gain)
    }
}

/// The session worker owns these streams. Creating the workspace does not
/// open the output device or microphone.
pub(crate) struct WorkspaceVoice {
    meter: super::voice_preferences::PeakMeter,
    pub(super) level: campfire_application::voice::settings::MicrophoneLevel,
    talk_input: Box<dyn crate::platform::TalkInput>,
    talk_gate: voice::gate::TalkGate,
    subscription: Option<VoiceSubscription>,
    audio: Option<Audio>,
    state: VoiceState,
    last_spoke: Option<Instant>,
    screen_outputs: usize,
    voice_peers: Option<Vec<campfire_networking::identity::EndpointId>>,
}

impl WorkspaceVoice {
    pub(super) fn with_idle_state(
        state: VoiceState,
        talk_input: Box<dyn crate::platform::TalkInput>,
    ) -> Self {
        Self {
            state,
            talk_input,
            meter: Default::default(),
            level: Default::default(),
            talk_gate: Default::default(),
            subscription: None,
            audio: None,
            last_spoke: None,
            screen_outputs: 0,
            voice_peers: None,
        }
    }

    fn set_peer_gain(&self, peer: &str, gain_percent: u16) {
        if let Some(audio) = &self.audio {
            audio.voice_volume(peer, gain_percent);
        }
    }

    pub(super) fn playout_statistics(
        &self,
        now: Instant,
    ) -> Option<
        std::collections::HashMap<
            String,
            campfire_application::media_statistics::VoicePlayoutStatistics,
        >,
    > {
        self.audio.as_ref()?.voice_playout_statistics(now)
    }

    pub(super) fn screen_audio_statistics(
        &self,
        peer: &str,
    ) -> Option<campfire_application::media_statistics::ScreenAudioStatistics> {
        self.audio.as_ref()?.screen_audio_statistics(peer)
    }

    pub(super) fn watch_screen_audio(
        &mut self,
        peer: &str,
        gain: f32,
        connection: &RoomConnection,
        settings: &Settings,
    ) -> anyhow::Result<()> {
        if self.audio.is_none() {
            self.voice_peers = None;
        }
        voice::ensure_output(
            &mut self.audio,
            &settings.output_device,
            self.state.deafened,
            processing(settings),
        )?;
        if let Some(audio) = &self.audio {
            connection
                .screen_delivery()
                .watch_audio(peer, audio.watch_screen_audio(peer, gain));
            self.screen_outputs += 1;
        }
        Ok(())
    }

    pub(super) fn unwatch_screen_audio(&mut self, peer: &str) {
        if let Some(audio) = &self.audio {
            audio.unwatch_screen_audio(peer);
            self.screen_outputs -= 1;
            if self.screen_outputs == 0 && self.state.channel.is_none() {
                self.audio = None;
            }
        }
    }

    pub(super) fn screen_volume(&self, peer: &str, gain: f32) {
        if let Some(audio) = &self.audio {
            audio.stream_volume(peer, gain);
        }
    }
    pub(crate) fn configure_notifications(
        &self,
        preferences: campfire_application::notifications::Sounds,
    ) {
        if let Some(audio) = &self.audio {
            audio.configure_notification_sounds(preferences);
        }
    }

    pub(crate) fn play_attention_sound(
        &self,
        sound: campfire_application::notifications::Sound,
        volume_percent: u16,
    ) -> bool {
        if let Some(audio) = &self.audio {
            audio.play_attention_sound(sound, volume_percent);
            true
        } else {
            false
        }
    }

    pub(super) fn stop_ringtone(&self) {
        if let Some(audio) = &self.audio {
            audio.stop_ringtone();
        }
    }

    pub(crate) fn participant_sound(&self, sound: ActivitySound, volume_percent: u16) {
        if let Some(audio) = &self.audio {
            audio.participant_sound(sound, volume_percent);
        }
    }

    pub(crate) fn state(&self) -> VoiceState {
        self.state
    }

    /// Switch streams on the existing mixer and preserve the room voice route.
    pub(crate) fn change_devices(
        &mut self,
        connection: &RoomConnection,
        previous: &Preferences,
        next: &Preferences,
    ) -> Result<(), SaveError> {
        let Some(audio) = &mut self.audio else {
            return Ok(());
        };
        let output_changed = previous.output_device != next.output_device;
        if output_changed {
            audio.change_output(&next.output_device).map_err(|error| {
                eprintln!("output device: {error:#}");
                SaveError::OutputDevice
            })?;
        }
        // Watching a screen can keep the output alive outside a voice channel.
        // Saving a device preference must not start capture in that case.
        if !needs_microphone(self.state) || previous.input_device == next.input_device {
            return Ok(());
        }

        let result = audio.microphone(
            connection.voice_sender().capture_sender(),
            &next.input_device,
            true,
        );
        if let Err(error) = result {
            eprintln!("input device: {error:#}");
            if output_changed && let Err(error) = audio.change_output(&previous.output_device) {
                eprintln!("restore output device: {error:#}");
                self.stop(connection);
            }
            return Err(SaveError::InputDevice);
        }
        Ok(())
    }

    pub(crate) fn apply(
        &mut self,
        request: VoiceRequest,
        connection: &RoomConnection,
        settings: &Settings,
    ) -> Result<(), VoiceError> {
        match request {
            VoiceRequest::Join(channel) => self.join(channel, connection, settings),
            VoiceRequest::Leave => {
                self.stop(connection);
                Ok(())
            }
            VoiceRequest::SetMuted(muted) => self.set_muted(muted, connection, settings),
            VoiceRequest::ToggleMuted => self.set_muted(!self.state.muted, connection, settings),
            VoiceRequest::ToggleDeafened => {
                self.set_deafened(!self.state.deafened, settings);
                Ok(())
            }
            VoiceRequest::SetDeafened(deafened) => {
                self.set_deafened(deafened, settings);
                Ok(())
            }
        }
    }

    fn set_deafened(&mut self, deafened: bool, settings: &Settings) {
        self.state.deafened = deafened;
        if let Some(audio) = &self.audio {
            audio.set_deafened(deafened);
            audio.allow_transmission(can_transmit(self.state, settings.push_to_talk));
        }
    }

    fn join(
        &mut self,
        channel: VoiceChannel,
        connection: &RoomConnection,
        settings: &Settings,
    ) -> Result<(), VoiceError> {
        if self.state.channel == Some(channel) {
            return Ok(());
        }

        voice::ensure_output(
            &mut self.audio,
            &settings.output_device,
            self.state.deafened,
            processing(settings),
        )
        .map_err(|error| {
            eprintln!("voice output: {error:#}");
            VoiceError::OutputDevice
        })?;
        let audio = self
            .audio
            .as_mut()
            .expect("ensure_output initializes audio");
        audio.allow_transmission(false);
        if self.state.channel.is_some() {
            connection.voice_sender().select_channel(None);
            self.subscription.take();
            audio.clear_voice_playback();
        }

        let mut room = RoomVoice::new(
            audio,
            &mut self.subscription,
            connection,
            &settings.input_device,
            &settings.voice_volumes,
        );
        let capture_error = voice::join(&mut room, channel, !self.state.muted).err();
        if let Some(error) = &capture_error {
            eprintln!("voice capture: {error:#}");
            if self.state.muted || voice::join(&mut room, channel, false).is_err() {
                self.stop(connection);
                return Err(VoiceError::InputDevice);
            }
            self.state.muted = true;
        }

        self.state.channel = Some(channel);
        self.voice_peers = None;
        audio.allow_transmission(can_transmit(self.state, settings.push_to_talk));
        self.last_spoke = None;
        capture_error.map_or(Ok(()), |_| Err(VoiceError::InputDevice))
    }

    fn set_muted(
        &mut self,
        muted: bool,
        connection: &RoomConnection,
        settings: &Settings,
    ) -> Result<(), VoiceError> {
        if self.state.channel.is_none() {
            self.state.muted = muted;
            return Ok(());
        }
        let audio = self.audio.as_mut().ok_or(VoiceError::OutputDisconnected)?;
        if muted == self.state.muted {
            return Ok(());
        }

        // Stop sending before closing the device. Opening a device keeps it
        // muted until the capture and the current voice-route epoch agree.
        audio.allow_transmission(false);
        audio
            .microphone(
                connection.voice_sender().capture_sender(),
                &settings.input_device,
                !muted,
            )
            .map_err(|error| {
                eprintln!("voice capture: {error:#}");
                VoiceError::InputDevice
            })?;
        self.state.muted = muted;
        self.last_spoke = None;
        audio.allow_transmission(can_transmit(self.state, settings.push_to_talk));
        Ok(())
    }

    pub(crate) fn poll(
        &mut self,
        connection: &RoomConnection,
        members: &[campfire_networking::room::Member],
        own_id: &str,
        settings: &Settings,
        focused_talk: bool,
    ) -> Option<String> {
        let live = needs_microphone(self.state) && !self.state.deafened;
        let transmit = if live && settings.push_to_talk {
            let down = self.talk_input.pressed(settings.talk_shortcut) || focused_talk;
            self.talk_gate
                .permits(settings.talk_shortcut, down, Instant::now())
        } else {
            self.talk_gate.reset();
            self.talk_input.release();
            live
        };
        let audio = self.audio.as_mut()?;
        // Compare the ordered binary IDs first. No formatting, sorting or
        // temporary peer list is needed on ticks with an unchanged roster.
        let peers = members.iter().filter_map(|member| {
            (self.state.channel.is_some()
                && member.presence.voice_route().channel() == self.state.channel)
                .then_some(member.address.id)
        });
        if self
            .voice_peers
            .as_ref()
            .is_none_or(|previous| !previous.iter().copied().eq(peers.clone()))
        {
            let current = self.voice_peers.get_or_insert_with(Vec::new);
            current.clear();
            current.extend(peers);
            let remote: Vec<_> = current
                .iter()
                .map(ToString::to_string)
                .filter(|peer| peer != own_id)
                .collect();
            audio.retain_voice_peers(&remote);
        }
        let feedback =
            voice::update_output(audio, transmit, self.state.deafened, processing(settings));
        self.level = self.meter.sample(audio.input_level(), feedback.clipped);
        if feedback.speaking {
            self.last_spoke = Some(Instant::now());
        }
        audio.recover_devices(
            connection.voice_sender().capture_sender(),
            &settings.input_device,
            needs_microphone(self.state),
        );
        feedback.error
    }

    pub(crate) fn set_talk_label(&mut self, label: &'static str) {
        self.talk_input.set_label(label);
    }

    pub(crate) fn speaking(&self) -> bool {
        self.state.channel.is_some()
            && !self.state.muted
            && !self.state.deafened
            && self
                .last_spoke
                .is_some_and(|spoke| spoke.elapsed() < SPEAKING_HOLD)
    }

    pub(crate) fn stop(&mut self, connection: &RoomConnection) {
        self.voice_peers = None;
        self.level = Default::default();
        self.meter = Default::default();
        self.talk_gate.reset();
        self.talk_input.release();
        if self.state.channel.take().is_some() {
            connection.voice_sender().select_channel(None);
        }
        self.subscription.take();
        if self.screen_outputs == 0 {
            self.audio = None;
        } else if let Some(audio) = &mut self.audio {
            audio.allow_transmission(false);
            let _ = audio.microphone(|_| false, "", false);
            audio.clear_voice_playback();
        }
        self.last_spoke = None;
    }
}

fn needs_microphone(state: VoiceState) -> bool {
    state.channel.is_some() && !state.muted
}

fn can_transmit(state: VoiceState, push_to_talk: bool) -> bool {
    // Gate a newly opened device until the controller samples the talk key.
    needs_microphone(state) && !state.deafened && !push_to_talk
}

pub(super) fn processing(settings: &Settings) -> InputProcessing {
    let mut activation = settings.voice_activation;
    activation.enabled &= !settings.push_to_talk;
    InputProcessing {
        gain_percent: settings.microphone_gain_percent,
        echo_cancellation: settings.echo_cancellation,
        effects: CaptureEffects {
            noise_suppression: settings.noise_suppression,
            automatic_gain: settings.automatic_gain,
        },
        activation,
    }
}

struct RoomVoice<'room> {
    audio: &'room mut Audio,
    subscription: &'room mut Option<VoiceSubscription>,
    room: &'room RoomConnection,
    input_device: &'room str,
    volumes: &'room HashMap<String, u16>,
}

impl<'room> RoomVoice<'room> {
    fn new(
        audio: &'room mut Audio,
        subscription: &'room mut Option<VoiceSubscription>,
        room: &'room RoomConnection,
        input_device: &'room str,
        volumes: &'room HashMap<String, u16>,
    ) -> Self {
        Self {
            audio,
            subscription,
            room,
            input_device,
            volumes,
        }
    }
}

impl VoiceSession for RoomVoice<'_> {
    type Error = anyhow::Error;

    fn subscribe_playback(&mut self) {
        self.subscription.take();
        let sink = self.audio.voice_sink(self.volumes);
        *self.subscription = Some(self.room.voice_events().subscribe(sink));
    }

    fn select_channel(&mut self, channel: Option<VoiceChannel>) {
        self.room.voice_sender().select_channel(channel);
    }

    fn set_capture(&mut self, enabled: bool) -> Result<(), Self::Error> {
        self.audio.microphone(
            self.room.voice_sender().capture_sender(),
            self.input_device,
            enabled,
        )
    }

    fn unsubscribe_playback(&mut self) {
        self.subscription.take();
        self.audio.clear_voice_playback();
    }
}

#[cfg(feature = "test-support")]
pub(in crate::room_workspace) mod tests {
    use super::*;

    pub fn workspace_starts_without_audio_and_transmission_requires_an_open_gate() {
        struct NoTalk;
        impl crate::platform::TalkInput for NoTalk {
            fn pressed(
                &mut self,
                _: campfire_application::profile::preferences::TalkShortcut,
            ) -> bool {
                false
            }
            fn release(&mut self) {}
            fn set_label(&mut self, _: &'static str) {}
        }
        let workspace = WorkspaceVoice::with_idle_state(VoiceState::default(), Box::new(NoTalk));
        assert!(workspace.audio.is_none());
        assert!(!workspace.speaking());
        assert!(!can_transmit(workspace.state(), false));

        let joined = VoiceState {
            channel: Some(campfire_domain::voice_channels::VoiceChannel::General),
            ..workspace.state()
        };
        assert!(can_transmit(joined, false));
        assert!(!can_transmit(joined, true));
        assert!(!can_transmit(
            VoiceState {
                deafened: true,
                ..joined
            },
            false
        ));
        assert!(!can_transmit(
            VoiceState {
                muted: true,
                ..joined
            },
            false
        ));
    }
}

impl Controller {
    pub(super) fn in_voice(&self) -> bool {
        self.room
            .as_ref()
            .is_some_and(|session| session.voice.state().channel.is_some())
    }

    pub(super) fn apply_voice(&mut self, request: VoiceRequest) {
        let activity = self.public_game();
        if matches!(request, VoiceRequest::Join(_)) {
            self.notification_audio = None;
        }
        let Some(session) = self.room.as_mut().filter(|session| session.room.is_some()) else {
            match request {
                VoiceRequest::ToggleMuted => self.idle_voice.muted = !self.idle_voice.muted,
                VoiceRequest::ToggleDeafened => {
                    self.idle_voice.deafened = !self.idle_voice.deafened
                }
                _ => {
                    self.output.send(RoomEvent::VoiceFailed {
                        error: RoomError::NotConnected,
                        state: self.idle_voice,
                    });
                    return;
                }
            }
            if let Some(opening) = &mut self.room {
                opening.voice = WorkspaceVoice::with_idle_state(
                    self.idle_voice,
                    self.ui.talk_input(self.copy.talk_shortcut_label()),
                );
            }
            self.output.send(RoomEvent::VoiceChanged(self.idle_voice));
            return;
        };
        let result = session
            .voice
            .apply(request, &session.connection, &self.settings)
            .map_err(RoomError::Voice);
        session.publish_presence(&self.settings, activity.as_deref());
        let state = session.voice.state();
        self.idle_voice = VoiceState {
            channel: None,
            ..state
        };
        if result.is_ok()
            || matches!(request, VoiceRequest::Join(channel) if state.channel == Some(channel))
        {
            self.output.send(RoomEvent::VoiceChanged(state));
            if let VoiceRequest::Join(channel) = request {
                self.remember_voice_channel(channel);
            }
        }
        if let Err(error) = result {
            self.output.send(RoomEvent::VoiceFailed { error, state });
        }
    }

    pub(super) fn remember_voice_channel(&mut self, channel: VoiceChannel) {
        let Some(room) = self.room.as_ref().and_then(|session| session.room.as_ref()) else {
            return;
        };
        if room.private_call {
            return;
        }
        if self.settings.selected_voice_channels.get(&room.id) == Some(&channel) {
            return;
        }
        let previous = self
            .settings
            .selected_voice_channels
            .insert(room.id.clone(), channel);
        if let Err(error) = profile_settings::save(&self.paths.settings, &self.settings) {
            if let Some(previous) = previous {
                self.settings
                    .selected_voice_channels
                    .insert(room.id.clone(), previous);
            } else {
                self.settings.selected_voice_channels.remove(&room.id);
            }
            eprintln!("voice channel settings: {error:#}");
            self.output
                .send(RoomEvent::Status(Notice::SettingsSaveFailed));
        }
    }
}

#[cfg(test)]
#[test]
fn output_only_sessions_must_never_open_the_microphone() {
    for (channel, muted, expected) in [
        (None, false, false),
        (None, true, false),
        (Some(VoiceChannel::General), true, false),
        (Some(VoiceChannel::General), false, true),
    ] {
        let state = VoiceState {
            channel,
            muted,
            deafened: false,
        };
        assert_eq!(needs_microphone(state), expected);
        assert_eq!(can_transmit(state, false), expected);
        assert!(!can_transmit(state, true));
        assert!(!can_transmit(
            VoiceState {
                deafened: true,
                ..state
            },
            false
        ));
    }
}
