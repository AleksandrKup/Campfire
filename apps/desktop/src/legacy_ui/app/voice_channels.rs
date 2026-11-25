use super::{Campfire, Settings};
use crate::localization::tr;
use crate::voice_channels::VoiceChannel;
use std::time::{Duration, Instant};

impl Settings {
    pub(super) fn selected_voice_channel(&self, room_id: Option<&str>) -> VoiceChannel {
        room_id
            .and_then(|room_id| self.selected_voice_channels.get(room_id))
            .copied()
            .unwrap_or_default()
    }
}

impl Campfire {
    pub(super) fn select_voice_channel(&mut self, channel: VoiceChannel) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.room.id.is_some() && self.room.handle.is_some(),
            tr!(join_a_room_first)
        );
        self.voice_page = true;
        self.friends_page = false;
        if self.call.in_voice && self.call.voice_channel == channel {
            return Ok(());
        }
        self.microphone_check.take();
        self.cancel_pending_invitations();
        self.call.in_voice = false;
        if let Some(handle) = &self.room.handle {
            handle.voice_sender().select_channel(None);
            if let Some(audio) = &mut self.call.audio {
                let _ = audio.microphone(
                    handle.voice_sender().capture_sender(),
                    &self.settings.input_device,
                    false,
                );
                audio.clear_voice_playback();
            }
        }
        self.call.voice_channel = channel;
        self.call.last_spoke = Instant::now() - Duration::from_secs(1);
        if let Some(room_id) = &self.room.id
            && !self.room.private_call
        {
            self.settings
                .selected_voice_channels
                .insert(room_id.clone(), channel);
            self.settings_changed_at = Some(Instant::now());
        }
        self.join_voice_channel()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_voice_channels_survive_reload_without_mixing_rooms_or_friend_volume() {
        let mut settings: Settings = serde_json::from_str(
            r#"{"schema_version":3,"voice_volumes":{"friend":200},"name":"Synthetic"}"#,
        )
        .unwrap();
        assert_eq!(
            settings.selected_voice_channel(Some("first")),
            VoiceChannel::General
        );
        settings
            .selected_voice_channels
            .insert("first".into(), VoiceChannel::Games);
        settings
            .selected_voice_channels
            .insert("second".into(), VoiceChannel::Chill);
        let restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(
            restored.selected_voice_channel(Some("first")),
            VoiceChannel::Games
        );
        assert_eq!(
            restored.selected_voice_channel(Some("second")),
            VoiceChannel::Chill
        );
        assert_eq!(restored.selected_voice_channel(None), VoiceChannel::General);
        assert_eq!(
            restored.selected_voice_channel(Some("third")),
            VoiceChannel::General
        );
        assert_eq!(restored.voice_volumes.get("friend"), Some(&200));
        assert_eq!(restored.name, "Synthetic");
    }
}
