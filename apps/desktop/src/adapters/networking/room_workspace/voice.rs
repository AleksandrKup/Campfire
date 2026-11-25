use crate::{
    localization::tr,
    networking::{desktop::RoomConnection, room::VoiceSubscription},
    profile_settings::Settings,
    voice_channels::VoiceChannel,
};
use campfire_application::{
    room::{VoiceRequest, VoiceState},
    voice::{
        self, AudioOutput, VoiceSession,
        settings::{CaptureEffects, InputProcessing, Preferences, SaveError},
    },
};
use campfire_audio::{Audio, sounds::ActivitySound};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const SPEAKING_HOLD: Duration = Duration::from_millis(180);

/// The Iced room worker owns these streams. Creating the workspace does not
/// open the output device or microphone.
#[derive(Default)]
pub(crate) struct WorkspaceVoice {
    subscription: Option<VoiceSubscription>,
    audio: Option<Audio>,
    state: VoiceState,
    last_spoke: Option<Instant>,
}

impl WorkspaceVoice {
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
        if self.state.muted || previous.input_device == next.input_device {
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
    ) -> Result<(), String> {
        match request {
            VoiceRequest::Join(channel) => self.join(channel, connection, settings),
            VoiceRequest::Leave => {
                self.stop(connection);
                Ok(())
            }
            VoiceRequest::SetMuted(muted) => self.set_muted(muted, connection, settings),
            VoiceRequest::SetDeafened(deafened) => {
                let audio = self
                    .audio
                    .as_ref()
                    .ok_or_else(|| tr!(audio_output_is_disconnected).to_owned())?;
                self.state.deafened = deafened;
                audio.set_deafened(deafened);
                audio.allow_transmission(can_transmit(self.state, settings.push_to_talk));
                Ok(())
            }
        }
    }

    fn join(
        &mut self,
        channel: VoiceChannel,
        connection: &RoomConnection,
        settings: &Settings,
    ) -> Result<(), String> {
        if self.state.channel == Some(channel) {
            return Ok(());
        }

        voice::ensure_output(
            &mut self.audio,
            &settings.output_device,
            self.state.deafened,
            processing(settings),
        )
        .map_err(|error| tr!(could_not_change_output_device, error = error))?;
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
        if let Err(error) = voice::join(&mut room, channel, false) {
            self.stop(connection);
            return Err(error.to_string());
        }

        self.state.channel = Some(channel);
        self.state.muted = true;
        self.last_spoke = None;
        Ok(())
    }

    fn set_muted(
        &mut self,
        muted: bool,
        connection: &RoomConnection,
        settings: &Settings,
    ) -> Result<(), String> {
        let audio = self
            .audio
            .as_mut()
            .ok_or_else(|| tr!(audio_output_is_disconnected).to_owned())?;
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
            .map_err(|error| tr!(could_not_enable_microphone, error = error))?;
        self.state.muted = muted;
        self.last_spoke = None;
        audio.allow_transmission(can_transmit(self.state, settings.push_to_talk));
        Ok(())
    }

    pub(crate) fn poll(&mut self, settings: &Settings) -> Option<String> {
        let audio = self.audio.as_ref()?;
        let feedback = voice::update_output(
            audio,
            can_transmit(self.state, settings.push_to_talk),
            self.state.deafened,
            processing(settings),
        );
        if feedback.speaking {
            self.last_spoke = Some(Instant::now());
        }
        feedback.error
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
        if self.state.channel.take().is_some() {
            connection.voice_sender().select_channel(None);
        }
        self.subscription.take();
        self.audio = None;
        self.state.muted = true;
        self.last_spoke = None;
    }
}

fn can_transmit(state: VoiceState, push_to_talk: bool) -> bool {
    // Iced does not supply the native hotkey state to this worker yet.
    state.channel.is_some() && !state.muted && !state.deafened && !push_to_talk
}

fn processing(settings: &Settings) -> InputProcessing {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_starts_without_audio_and_transmission_requires_an_open_gate() {
        let workspace = WorkspaceVoice::default();
        assert!(workspace.audio.is_none());
        assert!(!workspace.speaking());
        assert!(!can_transmit(workspace.state(), false));

        let joined = VoiceState {
            channel: Some(crate::voice_channels::VoiceChannel::General),
            muted: false,
            deafened: false,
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
