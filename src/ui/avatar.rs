use super::{controls, theme};
use crate::profile_avatar::ProfileAvatar;
use eframe::egui;
use std::collections::HashMap;

struct LoadedAvatar {
    digest: [u8; 32],
    pixels: image::RgbaImage,
    textures: HashMap<u32, egui::TextureHandle>,
}

#[derive(Default)]
pub(crate) struct AvatarTexture {
    loaded: Option<LoadedAvatar>,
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
            .is_none_or(|current| current.digest != digest)
        {
            self.loaded = avatar.rgba().map(|pixels| LoadedAvatar {
                digest,
                pixels,
                textures: HashMap::new(),
            });
        }
        let Some(loaded) = &mut self.loaded else {
            controls::avatar_at(painter, rectangle.center(), name, key, size, speaking);
            return;
        };
        let physical_side = (size * painter.ctx().pixels_per_point())
            .round()
            .clamp(1.0, loaded.pixels.width() as f32) as u32;
        let texture = loaded.textures.entry(physical_side).or_insert_with(|| {
            let pixels = display_pixels(&loaded.pixels, physical_side);
            painter.ctx().load_texture(
                "profile_avatar",
                egui::ColorImage::from_rgba_unmultiplied(
                    [physical_side as usize; 2],
                    pixels.as_raw(),
                ),
                egui::TextureOptions::LINEAR,
            )
        });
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

fn display_pixels(pixels: &image::RgbaImage, side: u32) -> image::RgbaImage {
    image::imageops::resize(pixels, side, side, image::imageops::FilterType::Lanczos3)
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
        let texture_id = texture.loaded.as_ref().unwrap().textures[&60].id();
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

    #[test]
    fn small_avatars_filter_details_instead_of_aliasing_them() {
        let pixels = image::RgbaImage::from_fn(96, 96, |horizontal, vertical| {
            let value = if (horizontal + vertical) % 2 == 0 {
                0
            } else {
                255
            };
            image::Rgba([value, value, value, 255])
        });
        for side in [32, 40, 48] {
            let filtered = display_pixels(&pixels, side);
            for vertical in 2..side - 2 {
                for horizontal in 2..side - 2 {
                    let value = filtered.get_pixel(horizontal, vertical)[0];
                    assert!((120..=136).contains(&value), "Aliased detail: {value}");
                }
            }
        }
    }
}
