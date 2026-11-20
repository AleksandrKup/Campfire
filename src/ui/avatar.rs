use super::{controls, theme};
use crate::profile_avatar::ProfileAvatar;
use eframe::egui;

#[derive(Default)]
pub(crate) struct AvatarTexture {
    loaded: Option<([u8; 32], egui::TextureHandle)>,
}

impl AvatarTexture {
    pub(crate) fn show(
        &mut self,
        interface: &mut egui::Ui,
        avatar: Option<&ProfileAvatar>,
        name: &str,
        key: &str,
        size: f32,
        speaking: bool,
    ) {
        let (rectangle, _) =
            interface.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
        self.paint_at(interface.painter(), rectangle, avatar, name, key, speaking);
    }

    pub(crate) fn paint_at(
        &mut self,
        painter: &egui::Painter,
        rectangle: egui::Rect,
        avatar: Option<&ProfileAvatar>,
        name: &str,
        key: &str,
        speaking: bool,
    ) {
        let size = rectangle.width();
        let Some(avatar) = avatar else {
            self.loaded = None;
            controls::avatar_at(painter, rectangle.center(), name, key, size, speaking);
            return;
        };
        let digest = avatar.digest();
        if self
            .loaded
            .as_ref()
            .is_none_or(|(current, _)| *current != digest)
        {
            self.loaded = texture(painter.ctx(), avatar).map(|texture| (digest, texture));
        }
        let Some((_, texture)) = &self.loaded else {
            controls::avatar_at(painter, rectangle.center(), name, key, size, speaking);
            return;
        };
        painter.circle_filled(
            rectangle.center(),
            size / 2.0,
            theme::control_surface_color(),
        );
        painter.image(
            texture.id(),
            rectangle,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        if speaking {
            painter.circle_stroke(
                rectangle.center(),
                size / 2.0 + 3.0,
                egui::Stroke::new(3.0, theme::success_color()),
            );
        }
    }
}

fn texture(context: &egui::Context, avatar: &ProfileAvatar) -> Option<egui::TextureHandle> {
    let mut pixels = avatar.rgba()?;
    let dimensions = [pixels.width() as usize, pixels.height() as usize];
    let radius = pixels.width() as f32 * 0.5;
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let distance = (x as f32 + 0.5 - radius).hypot(y as f32 + 0.5 - radius);
        let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
        pixel.0[3] = (f32::from(pixel.0[3]) * coverage).round() as u8;
    }
    Some(context.load_texture(
        "profile_avatar",
        egui::ColorImage::from_rgba_unmultiplied(dimensions, pixels.as_raw()),
        egui::TextureOptions::LINEAR,
    ))
}
