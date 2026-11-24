use super::Campfire;
use crate::media::screen::{PendingSharing, ShareQuality, Sharing, Source};
use crate::networking::room::Command;
use bytes::Bytes;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{Sender, error::TrySendError};

#[cfg(windows)]
const SOURCE_PREPARATION_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(target_os = "linux")]
const SOURCE_PREPARATION_TIMEOUT: Duration = Duration::from_secs(90);

fn unwatch_needs_retry(commands: &Sender<Command>, peer: &str) -> bool {
    matches!(
        commands.try_send(Command::Watch {
            peer: peer.to_owned(),
            enabled: false,
        }),
        Err(TrySendError::Full(_))
    )
}

pub(super) struct PendingShare {
    video: PendingSharing,
    audio: Option<(
        crate::media::desktop_audio::PreparedSource,
        tokio::sync::mpsc::Sender<Bytes>,
    )>,
    deadline: Instant,
}

#[cfg(target_os = "linux")]
mod wayland_audio;
#[cfg(target_os = "linux")]
pub(super) use wayland_audio::WaylandAudioApps;

#[cfg(target_os = "linux")]
fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

impl Campfire {
    pub(super) fn draw_share_audio_source(&mut self, interface: &mut eframe::egui::Ui) {
        use crate::media::desktop_audio::SourceSelection;
        use eframe::egui;

        for selection in SourceSelection::ALL {
            #[cfg(target_os = "linux")]
            let label = if selection == SourceSelection::FollowVideo && is_wayland() {
                "Звук экрана (все приложения, кроме Campfire)"
            } else {
                selection.label()
            };
            #[cfg(windows)]
            let label = selection.label();
            interface.radio_value(&mut self.settings.share_audio_source, selection, label);
        }
        if self.settings.share_audio_source == SourceSelection::OtherWindow {
            #[cfg(target_os = "linux")]
            if is_wayland() {
                self.wayland_audio_apps.draw(interface);
                interface.label(
                    "Передаётся звук только выбранного приложения и его дочерних процессов.",
                );
                return;
            }
            interface.label("Выбери окно приложения:");
            egui::ScrollArea::vertical()
                .id_salt("share_audio_windows")
                .max_height(90.0)
                .show(interface, |interface| {
                    for (name, source) in &self.sources {
                        if let Source::Window(window) = source {
                            interface.selectable_value(
                                &mut self.selected_audio_window,
                                Some(window.clone()),
                                name,
                            );
                        }
                    }
                });
        }
        #[cfg(windows)]
        interface.label(match self.settings.share_audio_source {
            SourceSelection::FollowVideo => {
                "Для экрана — все приложения, кроме Campfire. Для окна — его приложение \
                 и дочерние процессы, включая другие окна этого приложения."
            }
            SourceSelection::AllApplications => {
                "Передаётся общий звук приложений, включая их уведомления. \
                 Звук Campfire исключён, чтобы не возвращать голоса друзьям."
            }
            SourceSelection::OtherWindow => {
                "Передаётся звук выбранного приложения и дочерних процессов, включая \
                 другие его окна. После перезапуска окно нужно выбрать заново."
            }
        });
        #[cfg(target_os = "linux")]
        interface.label("Захват звука использует PulseAudio или pipewire-pulse.");
    }

    pub(super) fn close_share_dialog(&mut self) {
        self.share_dialog = false;
        self.share_preview.take();
        #[cfg(target_os = "linux")]
        {
            self.wayland_audio_apps = Default::default();
        }
    }

    pub(super) fn stop_share(&mut self) {
        self.close_share_dialog();
        self.pending_share.take();
        self.sharing.take();
        self.desktop_audio.take();
        self.update_own_stream_player();
    }

    fn remove_stream_player(&mut self, id: &str) -> bool {
        if let Some(room) = &self.room.handle {
            room.screen_delivery.unwatch(id);
        }
        if let Some(audio) = &self.call.audio {
            audio.unwatch_screen_audio(id);
        }
        if self.is_stream_in_window(id) {
            self.stream_window = None;
        }
        let was_playing = self.players.remove(id).is_some();
        self.frames.remove(id);
        if let Some(mut renderer) = self.renderers.remove(id)
            && let Some(graphics_context) = &self.graphics_context
        {
            renderer.destroy(graphics_context);
        }
        if self.focus.as_deref() == Some(id) {
            self.focus = None;
        }
        was_playing
    }

    pub(super) fn remove_view(&mut self, id: &str) {
        let was_watching = self.remove_stream_player(id) && id != self.room.own_id;
        if was_watching
            && let Some(handle) = &self.room.handle
            && unwatch_needs_retry(&handle.commands, id)
        {
            self.room.pending_unwatches.insert(id.to_owned());
        }
    }

    fn ensure_stream_player(&mut self, id: String) {
        let player = self.players.entry(id.clone()).or_insert_with(|| {
            let context = self.context.clone();
            crate::media::video::Player::with_frame_notification(
                &self.decoder_workers,
                move |delay| {
                    context.request_repaint_after_for(delay, eframe::egui::ViewportId::ROOT);
                },
            )
        });
        if let Some(room) = &self.room.handle {
            room.screen_delivery.watch(&id, player.input());
        }
        self.renderers.entry(id).or_insert_with(|| {
            crate::media::video_gl::Renderer::with_statistics(player.stats.clone())
        });
    }

    pub(super) fn update_own_stream_player(&mut self) {
        let own_id = self.room.own_id.clone();
        if self.sharing.is_some() && !self.settings.hide_own_stream {
            self.ensure_stream_player(own_id);
        } else {
            self.remove_stream_player(&own_id);
        }
    }

    pub(super) fn watch_stream(&mut self, id: String) -> anyhow::Result<()> {
        self.ensure_audio_output()?;
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Комната не подключена"))?;
        handle.commands.try_send(Command::Watch {
            peer: id.clone(),
            enabled: true,
        })?;
        self.room.pending_unwatches.remove(&id);
        if id != self.room.own_id
            && let Some(audio) = &self.call.audio
        {
            handle
                .screen_delivery
                .watch_audio(&id, audio.watch_screen_audio(&id, self.stream_gain(&id)));
        }
        self.ensure_stream_player(id);
        Ok(())
    }

    pub(super) fn retry_pending_unwatches(&mut self) {
        if let Some(handle) = &self.room.handle {
            self.room
                .pending_unwatches
                .retain(|peer| unwatch_needs_retry(&handle.commands, peer));
        }
    }

    pub(super) fn apply_stream_volume(&self, id: &str) {
        if let Some(audio) = &self.call.audio {
            audio.stream_volume(id, self.stream_gain(id));
        }
    }

    fn stream_gain(&self, id: &str) -> f32 {
        self.settings
            .stream_volumes
            .get(id)
            .map_or(1.0, |config| if config.muted { 0.0 } else { config.volume })
    }

    pub(super) fn selected_share_source(&self) -> anyhow::Result<Source> {
        self.sources
            .get(self.selected_source)
            .map(|(_, source)| source.clone())
            .ok_or_else(|| anyhow::anyhow!("Выбери экран или окно"))
    }

    fn prepare_share_audio(
        &self,
        source: &Source,
    ) -> anyhow::Result<crate::media::desktop_audio::PreparedSource> {
        #[cfg(target_os = "linux")]
        if is_wayland()
            && self.settings.share_audio_source
                == crate::media::desktop_audio::SourceSelection::OtherWindow
        {
            return self.wayland_audio_apps.prepare();
        }
        let selected_window = self.selected_audio_window.as_deref().filter(|selected| {
            self.sources
                .iter()
                .any(|(_, source)| matches!(source, Source::Window(window) if window == selected))
        });
        self.settings
            .share_audio_source
            .resolve(source, selected_window)?
            .prepare()
    }

    pub(super) fn start_share(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.pending_share.is_none(),
            "Источник уже подготавливается"
        );
        let source = self.selected_share_source()?;
        let audio_source = if self.settings.share_audio {
            Some(self.prepare_share_audio(&source)?)
        } else {
            None
        };
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Сначала войди в комнату"))?;
        self.share_preview.take();
        let video = Sharing::prepare(
            source.clone(),
            handle.screen.clone(),
            ShareQuality {
                encoder: self.settings.screen_encoder,
                resolution: self.settings.screen_resolution,
                frames_per_second: self.settings.screen_frames_per_second,
                minimum_bitrate_mbps: self.settings.screen_minimum_mbps,
                bitrate_limit_mbps: self.settings.screen_bitrate_limit(),
            },
            handle.video_send_pressure.clone(),
            &self.encoder_workers,
        );
        self.pending_share = Some(PendingShare {
            video,
            audio: audio_source.map(|source| (source, handle.system_audio.clone())),
            deadline: Instant::now() + SOURCE_PREPARATION_TIMEOUT,
        });
        self.close_share_dialog();
        self.save_settings();
        Ok(())
    }

    pub(super) fn poll_pending_share(&mut self) {
        let Some(pending) = &mut self.pending_share else {
            return;
        };
        let error = match pending.video.ready() {
            Ok(true) => None,
            Ok(false) if Instant::now() < pending.deadline => return,
            Ok(false) => Some("Источник не передал первый кадр вовремя".into()),
            Err(error) => Some(error.to_string()),
        };
        let Some(pending) = self.pending_share.take() else {
            return;
        };
        if let Some(error) = error {
            let message = if self.sharing.is_some() {
                "Не удалось сменить источник. Прежний источник продолжает работать."
            } else {
                "Не удалось начать трансляцию."
            };
            self.status = format!("{message} {error}");
            return;
        }
        let replacing = self.sharing.is_some();
        // Stop old producers before the new source can send to the same room.
        self.sharing.take();
        self.desktop_audio.take();
        self.sharing = Some(pending.video.activate());
        self.update_own_stream_player();
        self.desktop_audio = pending
            .audio
            .map(|(source, sender)| crate::media::desktop_audio::Capture::start(source, sender));
        self.voice_page = true;
        if replacing {
            self.status = "Источник трансляции заменён".into();
        }
    }
}
