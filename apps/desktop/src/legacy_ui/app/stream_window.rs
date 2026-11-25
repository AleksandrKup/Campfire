use super::Campfire;
use crate::localization::tr;
use campfire_application::playback::FramePresentation;
use eframe::egui;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(all(test, windows))]
mod tests;

pub(super) struct StreamWindow {
    peer_id: String,
    close_requested: Arc<AtomicBool>,
    last_frame: Option<u64>,
}

fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("detached_stream")
}

impl Campfire {
    pub(super) fn is_stream_in_window(&self, peer_id: &str) -> bool {
        self.stream_window
            .as_ref()
            .is_some_and(|window| window.peer_id == peer_id)
    }

    pub(super) fn open_stream_window(
        &mut self,
        context: &egui::Context,
        peer_id: String,
    ) -> anyhow::Result<()> {
        if !self.playback.is_watching(&peer_id) {
            anyhow::ensure!(peer_id != self.room.own_id, tr!(the_stream_has_ended));
            self.watch_stream(peer_id.clone())?;
        }
        self.update_call_presentation(super::call_presentation::Message::StreamRemovedFromGrid(
            &peer_id,
        ));
        if !self.is_stream_in_window(&peer_id) {
            self.stream_window = Some(StreamWindow {
                peer_id,
                close_requested: Arc::new(AtomicBool::new(false)),
                last_frame: None,
            });
        }
        let id = viewport_id();
        context.send_viewport_cmd_to(id, egui::ViewportCommand::Minimized(false));
        context.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
        Ok(())
    }

    pub(super) fn draw_stream_window(&mut self, context: &egui::Context) {
        if self.stream_window.as_ref().is_some_and(|window| {
            window.close_requested.load(Ordering::Relaxed)
                || !self.playback.is_watching(&window.peer_id)
        }) {
            self.stream_window = None;
        }
        let Some(window) = self.stream_window.as_mut() else {
            return;
        };
        let name = self
            .room
            .members
            .iter()
            .find(|member| member.address.id.to_string() == window.peer_id)
            .map_or(tr!(stream), |member| member.name.as_str());
        let id = viewport_id();
        let close_requested = window.close_requested.clone();
        let frame = self
            .video_presentation
            .detached_frame(&self.playback, &window.peer_id);
        let frame_id = frame.as_ref().map(FramePresentation::frame_id);
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("{name} · Campfire"))
            .with_inner_size([960.0, 540.0])
            .with_min_inner_size([320.0, 180.0]);
        context.show_viewport_deferred(id, builder, move |interface, class| {
            if interface.input(|input| {
                (class != egui::ViewportClass::EmbeddedWindow && input.viewport().close_requested())
                    || input.key_pressed(egui::Key::Escape)
            }) {
                close_requested.store(true, Ordering::Relaxed);
                interface.ctx().request_repaint_of(egui::ViewportId::ROOT);
                return;
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(egui::Color32::BLACK))
                .show(interface, |interface| {
                    if let Some(frame) = &frame {
                        let bounds = interface.max_rect();
                        frame.present((interface, bounds));
                    } else {
                        interface.centered_and_justified(|interface| {
                            interface.label(tr!(connecting));
                        });
                    }
                });
        });
        if window.last_frame != frame_id {
            window.last_frame = frame_id;
            context.request_repaint_of(id);
        }
    }
}
