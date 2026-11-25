//! The Campfire palette and controls shared by the main window.

mod icons;

pub(super) use icons::{Icon, icon};

use iced::{
    Color, Element, Theme, border,
    theme::Palette,
    widget::{button, container, image, text, text_input, tooltip},
};
use std::{sync::LazyLock, time::Duration};

pub(super) const RAIL: Color = Color::from_rgb8(13, 15, 18);
pub(super) const SIDEBAR: Color = Color::from_rgb8(18, 20, 24);
pub(super) const CHAT: Color = Color::from_rgb8(25, 27, 32);
pub(super) const SURFACE: Color = Color::from_rgb8(34, 37, 43);
pub(super) const INPUT: Color = Color::from_rgb8(43, 47, 55);
pub(super) const BORDER: Color = Color::from_rgb8(50, 50, 51);
pub(super) const TEXT: Color = Color::from_rgb8(243, 245, 248);
pub(super) const MUTED: Color = Color::from_rgb8(181, 190, 203);
pub(super) const ACCENT: Color = Color::from_rgb8(255, 191, 119);
pub(super) const ONLINE: Color = Color::from_rgb8(132, 199, 168);
pub(super) const DANGER: Color = Color::from_rgb8(255, 136, 128);
pub(super) const SELECTION: Color = Color::from_rgb8(54, 47, 45);
pub(super) const NOTICE: Color = Color::from_rgb8(67, 49, 35);

const DISABLED: Color = Color::from_rgb8(117, 124, 135);
const HOVERED: Color = Color::from_rgb8(59, 66, 79);
const ACCENT_HOVERED: Color = Color::from_rgb8(255, 208, 153);

pub(super) fn theme() -> Theme {
    Theme::custom(
        "Campfire",
        Palette {
            background: CHAT,
            text: TEXT,
            primary: ACCENT,
            success: ONLINE,
            warning: ACCENT,
            danger: DANGER,
        },
    )
}

pub(super) fn panel(color: Color) -> container::Style {
    container::Style::default().background(color).color(TEXT)
}

pub(super) fn rounded(color: Color, radius: f32) -> container::Style {
    panel(color).border(border::rounded(radius))
}

pub(super) fn quiet(_theme: &Theme, status: button::Status) -> button::Style {
    understated(status, TEXT)
}

pub(super) fn muted(_theme: &Theme, status: button::Status) -> button::Style {
    understated(status, MUTED)
}

pub(super) fn danger(_theme: &Theme, status: button::Status) -> button::Style {
    understated(status, DANGER)
}

fn understated(status: button::Status, foreground: Color) -> button::Style {
    let (background, foreground) = match status {
        button::Status::Active => (None, foreground),
        button::Status::Hovered => (Some(INPUT), TEXT),
        button::Status::Pressed => (Some(HOVERED), TEXT),
        button::Status::Disabled => (None, DISABLED),
    };
    button_style(background, foreground)
}

pub(super) fn selected(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => HOVERED,
        button::Status::Active | button::Status::Disabled => SELECTION,
    };
    button_style(Some(background), TEXT)
}

pub(super) fn accent(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, foreground) = match status {
        button::Status::Active | button::Status::Pressed => (ACCENT, RAIL),
        button::Status::Hovered => (ACCENT_HOVERED, RAIL),
        button::Status::Disabled => (INPUT, DISABLED),
    };
    button_style(Some(background), foreground)
}

fn button_style(background: Option<Color>, text_color: Color) -> button::Style {
    button::Style {
        background: background.map(Into::into),
        text_color,
        border: border::rounded(9),
        ..button::Style::default()
    }
}

pub(super) fn composer_input(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let foreground = if status == text_input::Status::Disabled {
        DISABLED
    } else {
        TEXT
    };
    text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: border::rounded(0),
        icon: MUTED,
        placeholder: MUTED,
        value: foreground,
        selection: HOVERED,
    }
}

pub(super) fn icon_button<'a, Message: Clone + 'a>(
    kind: Icon,
    color: Color,
    hint: &'a str,
    action: Option<Message>,
) -> Element<'a, Message> {
    let color = if action.is_some() { color } else { DISABLED };
    tooltip(
        button(icon(kind, 22.0, color))
            .style(muted)
            .padding(6)
            .on_press_maybe(action),
        text(hint).size(13),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .delay(Duration::from_millis(450))
    .style(|_| rounded(SURFACE, 6.0))
    .into()
}

pub(super) fn brand<'a, Message: 'a>() -> Element<'a, Message> {
    static LOGO: LazyLock<image::Handle> = LazyLock::new(|| {
        const PIXELS: &[u8; 64 * 64 * 4] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/Campfire.rgba"
        ));
        image::Handle::from_rgba(64, 64, PIXELS.as_slice())
    });
    image(LOGO.clone()).width(44).height(44).into()
}

pub(super) fn avatar<'a, Message: 'a>(
    id: &str,
    label: &str,
    image_handle: Option<&image::Handle>,
    size: f32,
) -> Element<'a, Message> {
    if let Some(handle) = image_handle {
        return image(handle.clone())
            .width(size)
            .height(size)
            .border_radius(size / 2.0)
            .into();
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
