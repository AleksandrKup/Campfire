use super::Audio;
use crate::{networking::desktop::RoomConnection, voice_channels::VoiceChannel};
use campfire_application::voice::VoiceSession;
use std::collections::HashMap;

pub(crate) struct RoomVoice<'room> {
    audio: &'room mut Audio,
    room: &'room RoomConnection,
    input_device: &'room str,
    volumes: &'room HashMap<String, u16>,
}

impl<'room> RoomVoice<'room> {
    pub(crate) fn new(
        audio: &'room mut Audio,
        room: &'room RoomConnection,
        input_device: &'room str,
        volumes: &'room HashMap<String, u16>,
    ) -> Self {
        Self {
            audio,
            room,
            input_device,
            volumes,
        }
    }
}

impl VoiceSession for RoomVoice<'_> {
    type Error = anyhow::Error;

    fn subscribe_playback(&mut self) {
        self.audio
            .receive_voice_from(self.room.voice_events(), self.volumes);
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
        self.audio.stop_receiving_voice();
    }
}
