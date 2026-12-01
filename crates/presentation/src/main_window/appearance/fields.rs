//! Native Iced controls styled with the desktop palette.

use iced::{
    Border, Color, Theme, border,
    theme::palette::mix,
    widget::{self, overlay::menu, text_input::Status as InputStatus},
};

pub(crate) const FORM_PADDING: [u16; 2] = [8, 10];

fn field_surface(theme: &Theme, status: InputStatus) -> (Color, Border) {
    let palette = theme.palette();
    let fill = mix(super::input(theme), palette.text, 0.014);
    let edge = super::divider(theme);
    let (background, outline) = match status {
        InputStatus::Active => (fill, mix(fill, edge, 0.65)),
        InputStatus::Hovered => (
            mix(fill, palette.text, 0.018),
            mix(edge, palette.text, 0.07),
        ),
        InputStatus::Focused { .. } => (
            mix(fill, palette.primary, 0.035),
            mix(edge, palette.primary, 0.58),
        ),
        InputStatus::Disabled => (
            theme.extended_palette().background.weak.color,
            Color::TRANSPARENT,
        ),
    };
    (background, border::rounded(10).width(1).color(outline))
}

fn choice_border(theme: &Theme, hovered: bool, selected: bool) -> Border {
    let well_edge = mix(super::divider(theme), super::MUTED, 0.30);
    let accent = theme.palette().primary;
    let color = if selected {
        accent
    } else if hovered {
        mix(well_edge, accent, 0.23)
    } else {
        well_edge
    };
    border::rounded(8).width(1).color(color)
}

pub(crate) fn text_input(theme: &Theme, status: InputStatus) -> widget::text_input::Style {
    let palette = theme.palette();
    let (background, border) = field_surface(theme, status);
    widget::text_input::Style {
        background: background.into(),
        border,
        icon: palette.primary,
        placeholder: super::MUTED,
        value: if status == InputStatus::Disabled {
            super::DISABLED
        } else {
            palette.text
        },
        selection: mix(background, palette.primary, 0.27),
    }
}

pub(crate) fn text_editor(
    theme: &Theme,
    status: widget::text_editor::Status,
) -> widget::text_editor::Style {
    let input_status = match status {
        widget::text_editor::Status::Active => InputStatus::Active,
        widget::text_editor::Status::Hovered => InputStatus::Hovered,
        widget::text_editor::Status::Focused { is_hovered } => InputStatus::Focused { is_hovered },
        widget::text_editor::Status::Disabled => InputStatus::Disabled,
    };
    let input = text_input(theme, input_status);
    widget::text_editor::Style {
        background: input.background,
        border: input.border,
        placeholder: input.placeholder,
        value: input.value,
        selection: input.selection,
    }
}

pub(crate) fn pick_list(
    theme: &Theme,
    status: widget::pick_list::Status,
) -> widget::pick_list::Style {
    let palette = theme.palette();
    let input_status = match status {
        widget::pick_list::Status::Active => InputStatus::Active,
        widget::pick_list::Status::Hovered => InputStatus::Hovered,
        widget::pick_list::Status::Opened { is_hovered } => InputStatus::Focused { is_hovered },
    };
    let (background, border) = field_surface(theme, input_status);
    widget::pick_list::Style {
        text_color: palette.text,
        placeholder_color: super::MUTED,
        handle_color: if matches!(status, widget::pick_list::Status::Opened { .. }) {
            palette.primary
        } else {
            super::MUTED
        },
        background: background.into(),
        border,
    }
}

pub(crate) fn pick_menu(theme: &Theme) -> menu::Style {
    let palette = theme.extended_palette();
    menu::Style {
        background: palette.background.weak.color.into(),
        border: border::rounded(8).width(1).color(super::divider(theme)),
        text_color: palette.background.base.text,
        selected_text_color: palette.primary.base.text,
        selected_background: palette.primary.base.color.into(),
        shadow: iced::Shadow::default(),
    }
}

pub(crate) fn checkbox(theme: &Theme, status: widget::checkbox::Status) -> widget::checkbox::Style {
    let (checked, hovered, disabled) = match status {
        widget::checkbox::Status::Active { is_checked } => (is_checked, false, false),
        widget::checkbox::Status::Hovered { is_checked } => (is_checked, true, false),
        widget::checkbox::Status::Disabled { is_checked } => (is_checked, false, true),
    };
    let palette = theme.palette();
    let background = if checked && !disabled {
        let face = if hovered {
            mix(palette.primary, palette.text, 0.10)
        } else {
            palette.primary
        };
        face.into()
    } else {
        super::input(theme).into()
    };
    widget::checkbox::Style {
        background,
        icon_color: if disabled {
            super::DISABLED
        } else {
            super::ACCENT_INK
        },
        border: choice_border(theme, hovered, checked && !disabled).rounded(5),
        text_color: disabled.then_some(super::DISABLED),
    }
}

pub(crate) fn radio(theme: &Theme, status: widget::radio::Status) -> widget::radio::Style {
    let (selected, hovered) = match status {
        widget::radio::Status::Active { is_selected } => (is_selected, false),
        widget::radio::Status::Hovered { is_selected } => (is_selected, true),
    };
    widget::radio::Style {
        background: super::input(theme).into(),
        dot_color: mix(theme.palette().primary, theme.palette().text, 0.14),
        border_width: 1.0,
        border_color: choice_border(theme, hovered, selected).color,
        text_color: None,
    }
}

pub(crate) fn slider(theme: &Theme, status: widget::slider::Status) -> widget::slider::Style {
    let palette = theme.palette();
    let handle = match status {
        widget::slider::Status::Active => palette.primary,
        widget::slider::Status::Hovered => mix(palette.primary, Color::WHITE, 0.20),
        widget::slider::Status::Dragged => palette.text,
    };
    let track = mix(super::divider(theme), super::MUTED, 0.19);
    widget::slider::Style {
        rail: widget::slider::Rail {
            backgrounds: (palette.primary.into(), track.into()),
            width: 4.0,
            border: border::rounded(2),
        },
        handle: widget::slider::Handle {
            shape: widget::slider::HandleShape::Circle { radius: 7.0 },
            background: handle.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
    }
}

pub(in crate::main_window) fn sidebar_scrollbar() -> widget::scrollable::Scrollbar {
    widget::scrollable::Scrollbar::new()
        .width(6)
        .scroller_width(6)
        .spacing(5)
}

pub(crate) fn scrollable(
    theme: &Theme,
    status: widget::scrollable::Status,
) -> widget::scrollable::Style {
    // Keep Iced's autoscroll behaviour and use the same treatment for both rails.
    let mut style = widget::scrollable::default(theme, status);
    let (horizontal, vertical) = match status {
        widget::scrollable::Status::Active { .. } => (false, false),
        widget::scrollable::Status::Hovered {
            is_horizontal_scrollbar_hovered,
            is_vertical_scrollbar_hovered,
            ..
        } => (
            is_horizontal_scrollbar_hovered,
            is_vertical_scrollbar_hovered,
        ),
        widget::scrollable::Status::Dragged {
            is_horizontal_scrollbar_dragged,
            is_vertical_scrollbar_dragged,
            ..
        } => (
            is_horizontal_scrollbar_dragged,
            is_vertical_scrollbar_dragged,
        ),
    };
    let rail = |active| {
        let thumb = if active {
            mix(super::divider(theme), theme.palette().primary, 0.32)
        } else {
            mix(super::divider(theme), super::MUTED, 0.23)
        };
        widget::scrollable::Rail {
            background: None,
            border: border::rounded(4),
            scroller: widget::scrollable::Scroller {
                background: thumb.into(),
                border: border::rounded(4),
            },
        }
    };
    style.horizontal_rail = rail(horizontal);
    style.vertical_rail = rail(vertical);
    style
}
