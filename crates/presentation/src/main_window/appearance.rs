//! Shared Iced palettes and styles for the desktop interface.

mod avatar;
pub(crate) mod fields;
mod icons;

pub(super) use avatar::{DisplayAvatar, avatar};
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

pub(crate) const TEXT: Color = Color::from_rgb8(241, 242, 245);
pub(crate) const MUTED: Color = Color::from_rgb8(172, 178, 189);
pub(crate) const ONLINE: Color = Color::from_rgb8(129, 215, 164);
pub(crate) const DANGER: Color = Color::from_rgb8(255, 154, 162);

pub(super) fn presence_color(mode: campfire_application::profile::status::Mode) -> Color {
    use campfire_application::profile::status::Mode;
    match mode {
        Mode::Online => ONLINE,
        Mode::Away => Color::from_rgb8(252, 184, 97),
        Mode::DoNotDisturb => DANGER,
        Mode::Invisible => MUTED,
    }
}

const DISABLED: Color = Color::from_rgb8(120, 126, 137);
const WARNING: Color = Color::from_rgb8(245, 193, 117);
pub(super) const ACCENT_INK: Color = Color::from_rgb8(22, 19, 23);
const CONTROL_RADIUS: f32 = 8.0;

pub(crate) fn theme(appearance: Appearance) -> Theme {
    let primary = accent_color(appearance.accent);
    let colors = surfaces(appearance.theme, primary);
    Theme::custom_with_fn(
        "Campfire",
        Palette {
            background: colors.workspace,
            text: TEXT,
            primary,
            success: ONLINE,
            warning: WARNING,
            danger: DANGER,
        },
        move |palette| {
            let mut extended = Extended::generate(palette);
            extended.background.weakest = Pair::new(colors.rail, TEXT);
            extended.background.weaker = Pair::new(colors.sidebar, TEXT);
            extended.background.weak = Pair::new(colors.raised, TEXT);
            extended.background.neutral = Pair::new(colors.input, TEXT);
            extended.background.strong = Pair::new(colors.divider, TEXT);
            extended.background.stronger = Pair::new(colors.hovered, TEXT);
            extended.primary.base = Pair {
                color: primary,
                text: ACCENT_INK,
            };
            extended.primary.weak = Pair::new(mix(colors.sidebar, primary, 0.064), TEXT);
            extended.primary.strong = Pair::new(mix(primary, Color::WHITE, 0.14), ACCENT_INK);
            extended
        },
    )
}

pub(crate) fn desktop_palette(theme: &Theme) -> campfire_application::desktop::DesktopPalette {
    let backgrounds = theme.extended_palette().background;
    let rgb = |color: Color| {
        let [red, green, blue, _] = color.into_rgba8();
        [red, green, blue]
    };
    campfire_application::desktop::DesktopPalette {
        caption: rgb(backgrounds.weaker.color),
        menu: rgb(backgrounds.weak.color),
        hover: rgb(backgrounds.stronger.color),
        divider: rgb(backgrounds.strong.color),
        text: rgb(theme.palette().text),
        accent: rgb(theme.palette().primary),
        danger: rgb(theme.palette().danger),
    }
}

pub(crate) fn accent_color(accent: AccentChoice) -> Color {
    match accent {
        AccentChoice::Campfire => Color::from_rgb8(255, 168, 120),
        AccentChoice::Blue => Color::from_rgb8(147, 191, 255),
        AccentChoice::Purple => Color::from_rgb8(200, 171, 253),
        AccentChoice::Green => Color::from_rgb8(142, 219, 166),
        AccentChoice::Pink => Color::from_rgb8(246, 169, 206),
    }
}

pub(crate) fn workspace_color(appearance: Appearance) -> Color {
    surfaces(appearance.theme, accent_color(appearance.accent)).workspace
}

fn surfaces(theme: ThemeChoice, accent: Color) -> Surfaces {
    let base = match theme {
        ThemeChoice::Classic => Surfaces {
            workspace: Color::from_rgb8(27, 27, 30),
            rail: Color::from_rgb8(16, 16, 19),
            sidebar: Color::from_rgb8(22, 22, 25),
            raised: Color::from_rgb8(34, 34, 38),
            input: Color::from_rgb8(38, 38, 43),
            divider: Color::from_rgb8(49, 49, 56),
            hovered: Color::from_rgb8(48, 47, 54),
        },
        ThemeChoice::Black => Surfaces {
            workspace: Color::from_rgb8(18, 18, 20),
            rail: Color::from_rgb8(9, 9, 11),
            sidebar: Color::from_rgb8(13, 13, 15),
            raised: Color::from_rgb8(26, 26, 29),
            input: Color::from_rgb8(32, 32, 35),
            divider: Color::from_rgb8(40, 40, 44),
            hovered: Color::from_rgb8(38, 38, 42),
        },
        ThemeChoice::Slate => Surfaces {
            workspace: Color::from_rgb8(27, 32, 42),
            rail: Color::from_rgb8(15, 18, 26),
            sidebar: Color::from_rgb8(21, 25, 34),
            raised: Color::from_rgb8(34, 40, 53),
            input: Color::from_rgb8(38, 45, 59),
            divider: Color::from_rgb8(49, 58, 74),
            hovered: Color::from_rgb8(47, 56, 73),
        },
    };
    let strength = match theme {
        ThemeChoice::Classic => 0.024,
        ThemeChoice::Black => 0.008,
        ThemeChoice::Slate => 0.022,
    };
    let tint = |surface| mix(surface, accent, strength);
    Surfaces {
        workspace: tint(base.workspace),
        rail: tint(base.rail),
        sidebar: tint(base.sidebar),
        raised: tint(base.raised),
        input: tint(base.input),
        divider: tint(base.divider),
        hovered: tint(base.hovered),
    }
}

struct Surfaces {
    workspace: Color,
    rail: Color,
    sidebar: Color,
    raised: Color,
    input: Color,
    divider: Color,
    hovered: Color,
}

pub(super) fn panel(color: Color) -> container::Style {
    container::Style::default().background(color).color(TEXT)
}

pub(super) fn rounded(color: Color, radius: f32) -> container::Style {
    panel(color).border(border::rounded(radius))
}

pub(crate) fn workspace(theme: &Theme) -> container::Style {
    panel(theme.palette().background)
}

pub(super) fn rail(theme: &Theme) -> container::Style {
    panel(theme.extended_palette().background.weakest.color)
}

pub(crate) fn sidebar(theme: &Theme) -> container::Style {
    panel(theme.extended_palette().background.weaker.color)
}

pub(crate) fn surface(theme: &Theme) -> container::Style {
    panel(theme.extended_palette().background.weak.color)
}

pub(crate) fn card(theme: &Theme, radius: f32) -> container::Style {
    surface(theme).border(border::rounded(radius).width(1).color(divider(theme)))
}

pub(crate) fn dialog(theme: &Theme) -> container::Style {
    surface(theme).border(border::rounded(16).width(1).color(divider(theme)))
}

pub(super) fn composer_well(theme: &Theme) -> container::Style {
    panel(input(theme)).border(border::rounded(12).width(1).color(divider(theme)))
}

pub(super) fn stage(theme: &Theme) -> container::Style {
    rail(theme)
}

pub(super) fn stage_tile(theme: &Theme) -> container::Style {
    rounded(theme.extended_palette().background.weaker.color, 12.0)
}

pub(super) fn notice_frame<'a, Message: 'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .width(Length::Fill)
        .padding([3, 10])
        .style(|theme| panel(mix(theme.palette().background, WARNING, 0.032)))
        .into()
}

pub(super) fn modal_overlay<'a, Message: 'a>(dialog: Element<'a, Message>) -> Element<'a, Message> {
    opaque(
        container(dialog)
            .padding(16)
            .center(Length::Fill)
            .style(|_| container::background(Color::BLACK.scale_alpha(0.64))),
    )
}

pub(super) fn input(theme: &Theme) -> Color {
    theme.extended_palette().background.neutral.color
}

pub(super) fn divider(theme: &Theme) -> Color {
    theme.extended_palette().background.strong.color
}

pub(crate) fn rule_style(theme: &Theme) -> iced::widget::rule::Style {
    iced::widget::rule::Style {
        color: divider(theme),
        ..iced::widget::rule::default(theme)
    }
}

pub(crate) fn quiet(theme: &Theme, status: button::Status) -> button::Style {
    button_face(theme, status, input(theme), TEXT)
}

pub(super) fn muted(theme: &Theme, status: button::Status) -> button::Style {
    button_face(theme, status, input(theme), MUTED)
}

pub(crate) fn danger(theme: &Theme, status: button::Status) -> button::Style {
    button_face(theme, status, mix(input(theme), DANGER, 0.035), DANGER)
}

fn button_face(
    theme: &Theme,
    status: button::Status,
    base: Color,
    foreground: Color,
) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Active => (base, foreground),
        button::Status::Hovered => (mix(base, Color::WHITE, 0.028), foreground),
        button::Status::Pressed => (mix(base, Color::BLACK, 0.24), foreground),
        button::Status::Disabled => (theme.extended_palette().background.weak.color, DISABLED),
    };
    button::Style {
        background: Some(background.into()),
        text_color,
        border: border::rounded(CONTROL_RADIUS),
        ..button::Style::default()
    }
}

pub(crate) fn link(theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered => Some(theme.extended_palette().background.stronger.color.into()),
        button::Status::Pressed => Some(input(theme).into()),
        _ => None,
    };
    button::Style {
        background,
        text_color: match status {
            button::Status::Active => MUTED,
            button::Status::Disabled => DISABLED,
            _ => TEXT,
        },
        border: border::rounded(CONTROL_RADIUS),
        ..button::Style::default()
    }
}

pub(crate) fn selected(theme: &Theme, status: button::Status) -> button::Style {
    let base = theme.extended_palette().primary.weak.color;
    // A chosen option can be disabled because pressing it again is a no-op.
    button_face(theme, status_for_selection(status), base, TEXT)
}

fn status_for_selection(status: button::Status) -> button::Status {
    if status == button::Status::Disabled {
        button::Status::Active
    } else {
        status
    }
}

pub(super) use selected as navigation_selection;

pub(crate) fn selected_tab(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        text_color: theme.palette().primary,
        ..selected(theme, status)
    }
}

pub(crate) fn accent(theme: &Theme, status: button::Status) -> button::Style {
    button_face(theme, status, theme.palette().primary, ACCENT_INK)
}

pub(super) fn toolbar_accent(theme: &Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let base = mix(
        palette.background.weak.color,
        palette.primary.weak.color,
        0.5,
    );
    button_face(theme, status, base, palette.primary.base.color)
}

pub(crate) fn success(theme: &Theme, status: button::Status) -> button::Style {
    button_face(theme, status, ONLINE, ACCENT_INK)
}

pub(crate) fn danger_button(theme: &Theme, status: button::Status) -> button::Style {
    button_face(theme, status, DANGER, ACCENT_INK)
}

pub(super) fn composer_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Color::TRANSPARENT.into(),
        border: border::rounded(0),
        icon: MUTED,
        placeholder: MUTED,
        value: if status == text_input::Status::Disabled {
            DISABLED
        } else {
            TEXT
        },
        selection: mix(input(theme), theme.palette().primary, 0.25),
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
        button(icon(kind, 18.0, color))
            .style(link)
            .padding(8)
            .on_press_maybe(action),
        text(hint).size(13),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .delay(Duration::from_millis(450))
    .style(|theme| card(theme, 8.0))
    .into()
}

pub(super) fn call_icon<'a, Message: Clone + 'a>(
    kind: Icon,
    active: bool,
    hint: &'a str,
    action: Option<Message>,
) -> Element<'a, Message> {
    sized_call_icon(kind, active, hint, action, 34.0)
}

pub(super) fn sized_call_icon<'a, Message: Clone + 'a>(
    kind: Icon,
    active: bool,
    hint: &'a str,
    action: Option<Message>,
    size: f32,
) -> Element<'a, Message> {
    let color = if action.is_none() {
        DISABLED
    } else if kind == Icon::Hangup {
        ACCENT_INK
    } else if active && matches!(kind, Icon::MicOff | Icon::AudioOff | Icon::StopSharing) {
        DANGER
    } else {
        TEXT
    };
    tooltip(
        button(container(icon(kind, (size - 6.0).min(18.0), color)).center(size))
            .padding(0)
            .style(move |theme, status| match kind {
                Icon::Hangup => danger_button(theme, status),
                Icon::MicOff | Icon::AudioOff | Icon::StopSharing if active => {
                    danger(theme, status)
                }
                _ if active => selected(theme, status),
                _ => link(theme, status),
            })
            .on_press_maybe(action),
        text(hint).size(13),
        tooltip::Position::Top,
    )
    .gap(4)
    .delay(Duration::from_millis(450))
    .style(|theme| card(theme, 8.0))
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
    image(LOGO.clone()).width(40).height(40).into()
}
