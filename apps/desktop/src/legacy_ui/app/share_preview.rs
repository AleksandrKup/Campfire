use super::Campfire;
use crate::localization::tr;
use campfire_application::capture_catalog::{CaptureJob, PreviewFrame};
use eframe::egui;
use std::time::Duration;

pub(super) enum SharePreview {
    Loading(Box<dyn CaptureJob<Output = PreviewFrame, Error = anyhow::Error>>),
    Ready(egui::TextureHandle),
    Failed(String),
}

impl Campfire {
    pub(super) fn start_share_preview(&mut self) {
        if !self.share_dialog {
            return;
        }
        self.share_preview.take();
        self.share_preview = Some(
            match self
                .selected_share_source()
                .and_then(|source| self.capture_sources.preview(source))
            {
                Ok(capture) => SharePreview::Loading(capture),
                Err(error) => SharePreview::Failed(error.to_string()),
            },
        );
    }

    pub(super) fn poll_share_preview(&mut self, context: &egui::Context) {
        if let Some(SharePreview::Loading(capture)) = &self.share_preview {
            match capture.poll() {
                Ok(Some(frame)) => {
                    let size = [frame.width as usize, frame.height as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &frame.rgba);
                    self.share_preview = Some(SharePreview::Ready(context.load_texture(
                        "share_source_preview",
                        image,
                        egui::TextureOptions::LINEAR,
                    )));
                }
                Ok(None) => context.request_repaint_after(Duration::from_millis(50)),
                Err(error) => self.share_preview = Some(SharePreview::Failed(error.to_string())),
            }
        }
    }

    pub(super) fn draw_share_preview(&self, interface: &mut egui::Ui) {
        match &self.share_preview {
            Some(SharePreview::Loading(_)) => {
                interface.horizontal(|interface| {
                    interface.spinner();
                    interface.label(tr!(getting_a_preview_frame));
                });
            }
            Some(SharePreview::Ready(texture)) => {
                interface.label(tr!(preview_visible_only_on_this_pc));
                let size = texture.size_vec2();
                let max_height =
                    (interface.ctx().content_rect().height() * 0.4).clamp(120.0, 260.0);
                let scale = (interface.available_width() / size.x)
                    .min(max_height / size.y)
                    .min(1.0);
                interface.image((texture.id(), size * scale));
            }
            Some(SharePreview::Failed(error)) => {
                interface.colored_label(crate::ui::theme::danger_color(), error);
            }
            None => {}
        }
    }
}
