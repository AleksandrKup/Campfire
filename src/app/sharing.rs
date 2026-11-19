use super::Campfire;
use crate::networking::room::Command;

impl Campfire {
    pub(super) fn stop_share(&mut self) {
        self.sharing.take();
        self.desktop_audio.take();
        let own = self.room.own_id.clone();
        self.remove_view(&own);
    }

    pub(super) fn remove_view(&mut self, id: &str) {
        self.players.remove(id);
        self.frames.remove(id);
        if let Some(mut renderer) = self.renderers.remove(id)
            && let Some(graphics_context) = &self.graphics_context
        {
            renderer.destroy(graphics_context);
        }
        if let Some(handle) = &self.room.handle {
            let _ = handle.commands.try_send(Command::Watch {
                peer: id.to_owned(),
                enabled: false,
            });
        }
        if let Some(audio) = &self.call.audio {
            audio.stream_volume(id, 0.0);
        }
        if self.focus.as_deref() == Some(id) {
            self.focus = None;
        }
    }

    pub(super) fn watch_stream(&mut self, id: String) -> anyhow::Result<()> {
        self.ensure_audio_output()?;
        self.players
            .entry(id.clone())
            .or_insert_with(crate::media::video::Player::new);
        self.renderers.entry(id.clone()).or_default();
        if let Some(handle) = &self.room.handle {
            handle.commands.try_send(Command::Watch {
                peer: id.clone(),
                enabled: true,
            })?;
        }
        self.apply_stream_volume(&id);
        Ok(())
    }

    pub(super) fn apply_stream_volume(&self, id: &str) {
        if let Some(audio) = &self.call.audio {
            let config = self
                .settings
                .stream_volumes
                .get(id)
                .cloned()
                .unwrap_or_default();
            audio.stream_volume(id, if config.muted { 0.0 } else { config.volume });
        }
    }

    pub(super) fn start_share(&mut self) -> anyhow::Result<()> {
        let source = self
            .sources
            .get(self.selected_source)
            .ok_or_else(|| anyhow::anyhow!("Выбери экран или окно"))?
            .1
            .clone();
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Сначала войди в комнату"))?;
        self.sharing = Some(crate::media::screen::Sharing::start(
            source.clone(),
            handle.screen.clone(),
            self.settings.screen_frames_per_second,
            self.settings.screen_megabits_per_second,
        ));
        if self.settings.share_audio {
            self.desktop_audio = Some(crate::media::desktop_audio::Capture::start(
                source,
                handle.system_audio.clone(),
            ));
        }
        self.players
            .insert(self.room.own_id.clone(), crate::media::video::Player::new());
        self.renderers.entry(self.room.own_id.clone()).or_default();
        self.voice_page = true;
        self.share_dialog = false;
        self.save_settings();
        Ok(())
    }
}
