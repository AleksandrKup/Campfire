//! Circular profile images shared by the timeline, member list and call grid.

use campfire_application::profile::Avatar;
use iced::{
    Color, Element,
    widget::{container, image, text},
};
use std::sync::Arc;

use super::rounded;

#[derive(Clone)]
pub(in crate::main_window) struct DisplayAvatar {
    source: Arc<[u8]>,
    round: image::Handle,
}

impl DisplayAvatar {
    pub(in crate::main_window) fn same_source(&self, avatar: &Avatar) -> bool {
        Arc::ptr_eq(&self.source, &avatar.rgba)
    }
}

impl From<Avatar> for DisplayAvatar {
    fn from(avatar: Avatar) -> Self {
        // Raster clipping in TinySkia does not apply Image::border_radius.
        // Mask the validated avatar once, when its source changes.
        let mut pixels = avatar.rgba.to_vec();
        let center_x = avatar.width as f32 * 0.5;
        let center_y = avatar.height as f32 * 0.5;
        let radius = center_x.min(center_y);
        let inner_radius_squared = (radius - 0.5).max(0.0).powi(2);
        for (row, line) in pixels
            .chunks_exact_mut(avatar.width as usize * 4)
            .enumerate()
        {
            let dy = row as f32 + 0.5 - center_y;
            let (pixels, _) = line.as_chunks_mut::<4>();
            for (column, pixel) in pixels.iter_mut().enumerate() {
                let dx = column as f32 + 0.5 - center_x;
                let distance_squared = dx * dx + dy * dy;
                if distance_squared > inner_radius_squared {
                    let coverage = (radius + 0.5 - distance_squared.sqrt()).clamp(0.0, 1.0);
                    pixel[3] = (f32::from(pixel[3]) * coverage).round() as u8;
                }
            }
        }
        Self {
            source: avatar.rgba,
            round: image::Handle::from_rgba(avatar.width, avatar.height, pixels),
        }
    }
}

pub(in crate::main_window) fn avatar<'a, Message: 'a>(
    id: &str,
    label: &str,
    image_handle: Option<&DisplayAvatar>,
    size: f32,
) -> Element<'a, Message> {
    if let Some(handle) = image_handle {
        return image(handle.round.clone()).width(size).height(size).into();
    }

    const COLORS: [Color; 5] = [
        Color::from_rgb8(104, 82, 132),
        Color::from_rgb8(64, 112, 117),
        Color::from_rgb8(132, 91, 63),
        Color::from_rgb8(71, 93, 143),
        Color::from_rgb8(130, 72, 88),
    ];
    let hash = id.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    let color = COLORS[hash as usize % COLORS.len()];
    let initial = label
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .collect::<String>();
    container(text(initial).size(size * 0.44))
        .center(size)
        .style(move |_| rounded(color, size / 2.0))
        .into()
}
