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
        painter.add(
            egui::epaint::RectShape::filled(rectangle, size / 2.0, egui::Color32::WHITE)
                .with_texture(
                    texture.id(),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                ),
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
    let pixels = avatar.rgba()?;
    let dimensions = [pixels.width() as usize, pixels.height() as usize];
    Some(context.load_texture(
        "profile_avatar",
        egui::ColorImage::from_rgba_unmultiplied(dimensions, pixels.as_raw()),
        egui::TextureOptions::LINEAR,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opaque_avatar_is_tessellated_as_a_circle() {
        let context = egui::Context::default();
        let avatar = ProfileAvatar::solid_for_test([230, 60, 70, 255]);
        let mut texture = AvatarTexture::default();
        let center = egui::pos2(60.0, 60.0);
        let rectangle = egui::Rect::from_center_size(center, egui::Vec2::splat(60.0));
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            texture.paint_at(
                interface.painter(),
                rectangle,
                Some(&avatar),
                "Avatar",
                "key",
                false,
            );
        });
        let texture_id = texture.loaded.as_ref().unwrap().1.id();
        let primitives = context.tessellate(output.shapes, output.pixels_per_point);
        let vertices = primitives
            .iter()
            .filter_map(|primitive| match &primitive.primitive {
                egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture_id => {
                    Some(&mesh.vertices)
                }
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        assert!(!vertices.is_empty());
        assert!(
            vertices
                .iter()
                .all(|vertex| vertex.pos.distance(center) <= 31.0)
        );
        output.textures_delta.clear();
    }
}
