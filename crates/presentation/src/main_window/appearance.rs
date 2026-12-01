//! The Campfire palette and controls shared by the main window.

mod icons;

pub(super) use icons::{Icon, icon};

use campfire_application::profile::preferences::{AccentChoice, Appearance, ThemeChoice};
use iced::{
    Color, Element, Length, Theme, border,
    theme::{
        Palette,
        palette::{Extended, Pair, mix},
    },
    widget::{button, container, image, opaque, text, text_input, tooltip},
};
use std::{sync::LazyLock, time::Duration};

pub(super) const TEXT: Color = Color::from_rgb8(243, 245, 248);
pub(super) const MUTED: Color = Color::from_rgb8(181, 190, 203);
pub(super) const ONLINE: Color = Color::from_rgb8(132, 199, 168);
pub(super) const DANGER: Color = Color::from_rgb8(255, 136, 128);
pub(super) const NOTICE: Color = Color::from_rgb8(67, 49, 35);

const DISABLED: Color = Color::from_rgb8(117, 124, 135);
const ACCENT_INK: Color = Color::from_rgb8(13, 15, 18);

pub(super) fn theme(appearance: Appearance) -> Theme {
    let colors = match appearance.theme {
        ThemeChoice::Classic => Surfaces {
            chat: Color::from_rgb8(25, 27, 32),
            rail: ACCENT_INK,
            sidebar: Color::from_rgb8(18, 20, 24),
            card: Color::from_rgb8(34, 37, 43),
            input: Color::from_rgb8(43, 47, 55),
            border: Color::from_rgb8(75, 81, 93),
            hovered: Color::from_rgb8(59, 66, 79),
        },
        ThemeChoice::Black => Surfaces {
            chat: Color::BLACK,
            rail: Color::from_rgb8(3, 3, 4),
            sidebar: Color::from_rgb8(6, 6, 8),
            card: Color::from_rgb8(18, 18, 22),
            input: Color::from_rgb8(26, 26, 31),
            border: Color::from_rgb8(75, 77, 86),
            hovered: Color::from_rgb8(39, 39, 46),
        },
        ThemeChoice::Slate => Surfaces {
            chat: Color::from_rgb8(34, 40, 48),
            rail: Color::from_rgb8(20, 26, 34),
            sidebar: Color::from_rgb8(26, 32, 40),
            card: Color::from_rgb8(44, 51, 60),
            input: Color::from_rgb8(55, 63, 74),
            border: Color::from_rgb8(90, 100, 112),
            hovered: Color::from_rgb8(64, 72, 84),
        },
    };
    let primary = match appearance.accent {
        AccentChoice::Campfire => Color::from_rgb8(255, 191, 119),
        AccentChoice::Blue => Color::from_rgb8(143, 196, 255),
        AccentChoice::Purple => Color::from_rgb8(181, 170, 255),
        AccentChoice::Green => ONLINE,
        AccentChoice::Pink => Color::from_rgb8(255, 168, 206),
    };
    let selection = if appearance == Appearance::default() {
        Color::from_rgb8(54, 47, 45)
    } else {
        let blend = |surface, accent| (surface * 7.0 + accent) / 8.0;
        Color::from_rgb(
            blend(colors.card.r, primary.r),
            blend(colors.card.g, primary.g),
            blend(colors.card.b, primary.b),
        )
    };
    Theme::custom_with_fn(
        "Campfire",
        Palette {
            background: colors.chat,
            text: TEXT,
            primary,
            success: ONLINE,
            warning: primary,
            danger: DANGER,
        },
        move |palette| {
            let mut extended = Extended::generate(palette);
            // Use the same palette slots for themed Campfire and standard Iced widgets.
            extended.background.weakest = Pair::new(colors.rail, TEXT);
            extended.background.weaker = Pair::new(colors.sidebar, TEXT);
            extended.background.weak = Pair::new(colors.card, TEXT);
            extended.background.neutral = Pair::new(colors.input, TEXT);
            extended.background.strong = Pair::new(colors.border, TEXT);
            extended.background.stronger = Pair::new(colors.hovered, TEXT);
            extended.primary.base = Pair {
                color: primary,
                text: ACCENT_INK,
            };
            extended.primary.weak = Pair::new(selection, TEXT);
            extended.primary.strong = Pair::new(mix(primary, Color::WHITE, 0.22), ACCENT_INK);
            extended
        },
    )
}

struct Surfaces {
    chat: Color,
    rail: Color,
    sidebar: Color,
    card: Color,
    input: Color,
    border: Color,
    hovered: Color,
}

pub(super) fn panel(color: Color) -> container::Style {
    container::Style::default().background(color).color(TEXT)
}

pub(super) fn rounded(color: Color, radius: f32) -> container::Style {
    panel(color).border(border::rounded(radius))
}

pub(super) fn chat(theme: &Theme) -> container::Style {
    panel(theme.palette().background)
}

pub(super) fn rail(theme: &Theme) -> container::Style {
    panel(theme.extended_palette().background.weakest.color)
}

pub(super) fn sidebar(theme: &Theme) -> container::Style {
    panel(theme.extended_palette().background.weaker.color)
}

pub(super) fn surface(theme: &Theme) -> container::Style {
    panel(theme.extended_palette().background.weak.color)
}

pub(super) fn card(theme: &Theme, radius: f32) -> container::Style {
    surface(theme).border(border::rounded(radius))
}

pub(super) fn dialog(theme: &Theme) -> container::Style {
    chat(theme).border(border::rounded(16).width(1).color(divider(theme)))
}

pub(super) fn notice_frame<'a, Message: 'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .width(Length::Fill)
        .padding([3, 10])
        .style(|_| panel(NOTICE))
        .into()
}

pub(super) fn modal_overlay<'a, Message: 'a>(dialog: Element<'a, Message>) -> Element<'a, Message> {
    opaque(
        container(dialog)
            .padding(16)
            .center(Length::Fill)
            .style(|_| container::background(Color::from_rgba8(0, 0, 0, 156.0 / 255.0))),
    )
}

pub(super) fn input(theme: &Theme) -> Color {
    theme.extended_palette().background.neutral.color
}

pub(super) fn divider(theme: &Theme) -> Color {
    theme.extended_palette().background.strong.color
}

pub(super) fn quiet(theme: &Theme, status: button::Status) -> button::Style {
    understated(theme, status, TEXT)
}

pub(super) fn muted(theme: &Theme, status: button::Status) -> button::Style {
    understated(theme, status, MUTED)
}

pub(super) fn danger(theme: &Theme, status: button::Status) -> button::Style {
    understated(theme, status, DANGER)
}

fn understated(theme: &Theme, status: button::Status, foreground: Color) -> button::Style {
    let (background, foreground) = match status {
        button::Status::Active => (None, foreground),
        button::Status::Hovered => (Some(input(theme)), TEXT),
        button::Status::Pressed => (
            Some(theme.extended_palette().background.stronger.color),
            TEXT,
        ),
        button::Status::Disabled => (None, DISABLED),
    };
    button_style(background, foreground)
}

pub(super) fn selected(theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => {
            theme.extended_palette().background.stronger.color
        }
        button::Status::Active | button::Status::Disabled => {
            theme.extended_palette().primary.weak.color
        }
    };
    button_style(Some(background), TEXT)
}

pub(super) fn selected_tab(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        text_color: theme.palette().primary,
        ..selected(theme, status)
    }
}

pub(super) fn accent(theme: &Theme, status: button::Status) -> button::Style {
    let primary = theme.extended_palette().primary;
    let color = match status {
        button::Status::Active | button::Status::Pressed => primary.base,
        button::Status::Hovered => primary.strong,
        button::Status::Disabled => return button_style(Some(input(theme)), DISABLED),
    };
    button_style(Some(color.color), color.text)
}

fn button_style(background: Option<Color>, text_color: Color) -> button::Style {
    button::Style {
        background: background.map(Into::into),
        text_color,
        border: border::rounded(9),
        ..button::Style::default()
    }
}

pub(super) fn composer_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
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
        selection: theme.extended_palette().background.stronger.color,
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
    .style(|theme| card(theme, 6.0))
    .into()
}

pub(super) fn call_icon<'a, Message: Clone + 'a>(
    kind: Icon,
    active: bool,
    hint: &'a str,
    action: Option<Message>,
) -> Element<'a, Message> {
    let color = if action.is_none() {
        DISABLED
    } else if active {
        DANGER
    } else {
        TEXT
    };
    tooltip(
        button(icon(kind, 22.0, color))
            .padding(6)
            .style(move |theme, status| {
                let fill = if active && status != button::Status::Disabled {
                    Some(Color::from_rgb8(73, 36, 40))
                } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    Some(theme.extended_palette().background.weak.color)
                } else {
                    None
                };
                let mut style = button_style(fill, color);
                style.border = border::rounded(7);
                style
            })
            .on_press_maybe(action),
        text(hint).size(13),
        tooltip::Position::Top,
    )
    .gap(4)
    .delay(Duration::from_millis(450))
    .style(|theme| card(theme, 6.0))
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
