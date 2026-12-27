//! Shared Iced palettes and styles for the desktop interface.

mod avatar;
mod single_line;
pub(super) use single_line::single_line;
mod clock;
pub(crate) mod fields;
mod icons;
pub(super) use clock::Clock;
#[cfg(windows)]
pub(super) mod motion;
pub(super) mod new_year;

pub(super) use avatar::{DisplayAvatar, avatar};
pub(super) use icons::{Icon, icon};

use campfire_application::profile::preferences::{AccentChoice, Appearance, ThemeChoice};
use iced::{
    Color, Element, Length, Theme, border,
    theme::{
        Palette,
        palette::{Extended, Pair, mix},
    },
    widget::{button, container, image, text, text_input, tooltip},
};
use std::{
    sync::{LazyLock, Once},
    time::Duration,
};

pub(crate) const TEXT: Color = Color::from_rgb8(243, 245, 248);
pub(crate) const MUTED: Color = Color::from_rgb8(181, 190, 203);
pub(crate) const ONLINE: Color = Color::from_rgb8(132, 199, 168);
pub(crate) const DANGER: Color = Color::from_rgb8(255, 136, 128);

pub(super) fn presence_color(mode: campfire_application::profile::status::Mode) -> Color {
    use campfire_application::profile::status::Mode;
    match mode {
        Mode::Online => ONLINE,
        Mode::Away => Color::from_rgb8(252, 184, 97),
        Mode::DoNotDisturb => DANGER,
        Mode::Invisible => MUTED,
    }
}

pub(super) const DISABLED: Color = Color::from_rgb8(120, 126, 137);
pub(super) const WARNING: Color = Color::from_rgb8(245, 193, 117);
pub(super) const ACCENT_INK: Color = Color::from_rgb8(22, 19, 23);
const CONTROL_RADIUS: f32 = 8.0;
pub(crate) const DIALOG_RADIUS: f32 = 16.0;

pub(crate) fn configure_system_fonts() {
    static CONFIGURE: Once = Once::new();
    CONFIGURE.call_once(|| {
        let preferred = if cfg!(target_os = "windows") {
            ["Segoe UI", "Arial", "Open Sans"]
        } else {
            ["Ubuntu", "DejaVu Sans", "Liberation Sans"]
        };
        let mut fonts = iced::advanced::graphics::text::font_system()
            .write()
            .expect("Iced font system");
        let database = fonts.raw().db_mut();
        for family in preferred {
            if database
                .faces()
                .any(|face| face.families.iter().any(|(name, _)| name == family))
            {
                database.set_sans_serif_family(family);
                break;
            }
        }
    });
}

pub(crate) fn theme(appearance: Appearance) -> Theme {
    let primary = accent_color(appearance.accent);
    let colors = surfaces(appearance.theme);
    let selection = if appearance == Appearance::default() {
        Color::from_rgb8(54, 47, 45)
    } else {
        // Iced blends in linear RGB. Limit the tint so secondary labels
        // and the selected tab's accent remain legible on lighter panels.
        let panel = colors.raised.relative_luminance();
        let accent = primary.relative_luminance();
        let max_background = (MUTED.relative_luminance().min(accent) + 0.05) / 4.6 - 0.05;
        let tint = ((max_background - panel) / (accent - panel)).clamp(0.0, 0.125);
        mix(colors.raised, primary, tint)
    };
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
            extended.primary.weak = Pair::new(selection, TEXT);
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
        AccentChoice::Campfire => Color::from_rgb8(255, 191, 119),
        AccentChoice::Blue => Color::from_rgb8(143, 196, 255),
        AccentChoice::Purple => Color::from_rgb8(181, 170, 255),
        AccentChoice::Green => ONLINE,
        AccentChoice::Pink => Color::from_rgb8(255, 168, 206),
    }
}

pub(crate) fn workspace_color(appearance: Appearance) -> Color {
    surfaces(appearance.theme).workspace
}

fn surfaces(theme: ThemeChoice) -> Surfaces {
    match theme {
        ThemeChoice::Classic => Surfaces {
            workspace: Color::from_rgb8(25, 27, 32),
            rail: Color::from_rgb8(13, 15, 18),
            sidebar: Color::from_rgb8(18, 20, 24),
            raised: Color::from_rgb8(34, 37, 43),
            input: Color::from_rgb8(43, 47, 55),
            divider: Color::from_rgb8(75, 81, 93),
            hovered: Color::from_rgb8(59, 66, 79),
        },
        ThemeChoice::Black => Surfaces {
            workspace: Color::BLACK,
            rail: Color::from_rgb8(3, 3, 4),
            sidebar: Color::from_rgb8(6, 6, 8),
            raised: Color::from_rgb8(18, 18, 22),
            input: Color::from_rgb8(26, 26, 31),
            divider: Color::from_rgb8(75, 77, 86),
            hovered: Color::from_rgb8(39, 39, 46),
        },
        ThemeChoice::Slate => Surfaces {
            workspace: Color::from_rgb8(34, 40, 48),
            rail: Color::from_rgb8(20, 26, 34),
            sidebar: Color::from_rgb8(26, 32, 40),
            raised: Color::from_rgb8(44, 51, 60),
            input: Color::from_rgb8(55, 63, 74),
            divider: Color::from_rgb8(90, 100, 112),
            hovered: Color::from_rgb8(64, 72, 84),
        },
        ThemeChoice::NewYear => Surfaces {
            workspace: Color::from_rgb8(15, 34, 37),
            rail: Color::from_rgb8(6, 19, 23),
            sidebar: Color::from_rgb8(10, 27, 30),
            raised: Color::from_rgb8(23, 45, 47),
            input: Color::from_rgb8(32, 57, 59),
            divider: Color::from_rgb8(61, 93, 93),
            hovered: Color::from_rgb8(39, 68, 69),
        },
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
    surface(theme).border(
        border::rounded(DIALOG_RADIUS)
            .width(1)
            .color(divider(theme)),
    )
}

pub(super) fn composer_well(theme: &Theme) -> container::Style {
    panel(input(theme)).border(border::rounded(12).width(1).color(divider(theme)))
}

pub(super) fn stage(_: &Theme) -> container::Style {
    panel(Color::from_rgb8(5, 5, 7))
}

pub(super) fn stage_tile(_: &Theme) -> container::Style {
    rounded(Color::from_rgb8(37, 39, 46), 12.0)
}

pub(super) fn notice_frame<'a, Message: 'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(iced::widget::row![
        iced::widget::space().height(29),
        content
    ])
    .width(Length::Fill)
    .padding([3, 10])
    .style(|theme| panel(mix(theme.palette().background, WARNING, 0.032)))
    .into()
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
    let mut style = button_face(theme, status_for_selection(status), base, TEXT);
    if status == button::Status::Hovered
        && let Some(iced::Background::Color(hover)) = style.background
        && (MUTED.relative_contrast(hover) < 4.5
            || theme.palette().primary.relative_contrast(hover) < 4.5)
    {
        style.background = Some(mix(base, Color::BLACK, 0.15).into());
    }
    style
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

/// Iced image handles expect straight alpha, while tiny-skia draws premultiplied RGBA.
fn image_from_pixmap(pixmap: &tiny_skia::Pixmap) -> image::Handle {
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    image::Handle::from_rgba(pixmap.width(), pixmap.height(), rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_remains_readable_for_every_theme_and_accent() {
        for choice in ThemeChoice::ALL {
            for accent in AccentChoice::ALL {
                let theme = theme(Appearance {
                    theme: choice,
                    accent,
                });
                let palette = theme.extended_palette();
                for background in [
                    theme.palette().background,
                    palette.background.weaker.color,
                    palette.background.weakest.color,
                    palette.background.weak.color,
                    palette.background.neutral.color,
                    palette.background.stronger.color,
                    palette.primary.weak.color,
                ] {
                    for foreground in [TEXT, MUTED] {
                        assert!(
                            foreground.relative_contrast(background) >= 4.5,
                            "{choice:?} {accent:?}: {foreground:?} on {background:?}"
                        );
                    }
                }
                assert!(ACCENT_INK.relative_contrast(theme.palette().primary) >= 4.5);
                for status in [
                    button::Status::Active,
                    button::Status::Hovered,
                    button::Status::Pressed,
                ] {
                    let tab = selected_tab(&theme, status);
                    let Some(iced::Background::Color(fill)) = tab.background else {
                        panic!("missing selected tab fill")
                    };
                    assert!(
                        tab.text_color.relative_contrast(fill) >= 4.5,
                        "{choice:?} {accent:?} {status:?}"
                    );
                    assert!(MUTED.relative_contrast(fill) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn classic_palette_matches_the_portable_theme() {
        let theme = theme(Appearance::default());
        let desktop = desktop_palette(&theme);
        assert_eq!(theme.palette().background.into_rgba8(), [25, 27, 32, 255]);
        assert_eq!(desktop.caption, [18, 20, 24]);
        assert_eq!(desktop.menu, [34, 37, 43]);
        assert_eq!(desktop.accent, [255, 191, 119]);
        assert_eq!(
            theme.extended_palette().primary.weak.color.into_rgba8(),
            [54, 47, 45, 255]
        );
    }

    #[test]
    fn software_pick_list_text_respects_the_scroll_and_damage_clip() {
        use iced::advanced::{
            Renderer as _,
            text::{self, Renderer as _},
        };
        use iced::{Font, Point, Rectangle, Size, alignment};
        use iced_tiny_skia::{Renderer, graphics::Viewport};

        for scale in [1, 2] {
            let width = 168 * scale;
            let height = 88 * scale;
            let viewport = Viewport::with_physical_size(Size::new(width, height), scale as f32);
            let mut renderer = Renderer::new(Font::DEFAULT, 16.into());
            let mut frame = tiny_skia::Pixmap::new(width, height).unwrap();
            let mut mask = tiny_skia::Mask::new(width, height).unwrap();
            let clip = Rectangle::new(Point::new(8., 20.), Size::new(148., 36.));
            // Like Iced's pick list, the label and arrow are vertically centered
            // and pass the viewport as their clip, including during scrolling.
            renderer.with_layer(clip, |renderer| {
                for (alignment, x) in [(text::Alignment::Left, 10.), (text::Alignment::Right, 154.)]
                {
                    for y in [20., 38., 56.] {
                        renderer.fill_text(
                            text::Text {
                                content: "Menu".to_owned(),
                                bounds: Size::new(64., 20.),
                                size: 15.into(),
                                line_height: text::LineHeight::Absolute(20.into()),
                                font: Font::DEFAULT,
                                align_x: alignment,
                                align_y: alignment::Vertical::Center,
                                shaping: text::Shaping::Basic,
                                wrapping: text::Wrapping::None,
                            },
                            Point::new(x, y),
                            Color::WHITE,
                            clip,
                        );
                    }
                }
            });
            renderer.draw(
                &mut frame.as_mut(),
                &mut mask,
                &viewport,
                &[Rectangle::new(Point::ORIGIN, viewport.logical_size())],
                Color::BLACK,
            );
            let mut painted = 0;
            for (index, pixel) in frame.pixels().iter().enumerate() {
                if pixel.red() != 0 {
                    let y = index as u32 / width;
                    assert!(
                        (20 * scale..56 * scale).contains(&y),
                        "paint below/above viewport at y={y}, scale={scale}"
                    );
                    painted += 1;
                }
            }
            assert!(painted > 10, "visible labels must still render");
        }
    }

    #[test]
    fn accent_changes_the_selection_without_recoloring_the_surfaces() {
        for choice in ThemeChoice::ALL {
            let campfire = theme(Appearance {
                theme: choice,
                accent: AccentChoice::Campfire,
            });
            let purple = theme(Appearance {
                theme: choice,
                accent: AccentChoice::Purple,
            });
            let campfire_desktop = desktop_palette(&campfire);
            let purple_desktop = desktop_palette(&purple);
            assert_eq!(campfire.palette().background, purple.palette().background);
            assert_eq!(campfire_desktop.menu, purple_desktop.menu);
            assert_ne!(campfire_desktop.accent, purple_desktop.accent);
            assert_ne!(
                campfire.extended_palette().primary.weak.color,
                purple.extended_palette().primary.weak.color
            );
        }
    }
}
