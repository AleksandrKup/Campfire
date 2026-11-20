use crate::ui::theme::{
    accent_color, background_color, border_color, muted_text_color, rail_color, sidebar_color,
    surface_color,
};
use eframe::egui::{self, Color32, RichText, Stroke};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    Profile,
    Application,
    Voice,
    Notifications,
    Storage,
}

impl SettingsPage {
    fn label(self) -> &'static str {
        match self {
            Self::Profile => "Профиль",
            Self::Application => "Приложение",
            Self::Voice => "Голос",
            Self::Notifications => "Уведомления",
            Self::Storage => "Память и файлы",
        }
    }
}

pub fn show(
    context: &egui::Context,
    mut page: SettingsPage,
    draw_page: impl FnOnce(&mut egui::Ui, SettingsPage),
) -> (SettingsPage, bool) {
    let available = context.content_rect().size();
    let width = (available.x - 40.0).clamp(560.0, 856.0);
    let body_height = (available.y - 150.0).clamp(270.0, 502.0);
    let navigation_width = 166.0;
    let modal = egui::Modal::new(egui::Id::new("campfire_settings"))
        .backdrop_color(Color32::from_black_alpha(156))
        .frame(
            egui::Frame::new()
                .corner_radius(16)
                .fill(background_color())
                .stroke(Stroke::new(1.0, border_color())),
        )
        .show(context, |interface| {
            interface.set_width(width);
            interface.spacing_mut().item_spacing.y = 0.0;
            egui::Frame::new()
                .corner_radius(egui::CornerRadius {
                    nw: 16,
                    ne: 16,
                    sw: 0,
                    se: 0,
                })
                .fill(surface_color())
                .inner_margin(egui::Margin::symmetric(22, 14))
                .show(interface, |interface| {
                    interface.set_width(width - 44.0);
                    interface.label(RichText::new("Настройки").strong().size(22.0));
                });
            interface.horizontal_top(|interface| {
                interface.spacing_mut().item_spacing.x = 0.0;
                egui::Frame::new()
                    .fill(sidebar_color())
                    .inner_margin(12)
                    .show(interface, |interface| {
                        interface.vertical(|interface| {
                            interface.set_width(navigation_width - 24.0);
                            interface.set_min_height(body_height - 24.0);
                            interface.spacing_mut().item_spacing.y = 5.0;
                            for item in [
                                SettingsPage::Profile,
                                SettingsPage::Application,
                                SettingsPage::Voice,
                                SettingsPage::Notifications,
                                SettingsPage::Storage,
                            ] {
                                let selected = page == item;
                                let label = RichText::new(item.label()).color(if selected {
                                    accent_color()
                                } else {
                                    muted_text_color()
                                });
                                let button = egui::Button::new(if selected {
                                    label.strong()
                                } else {
                                    label
                                })
                                .selected(selected)
                                .corner_radius(8)
                                .min_size(egui::vec2(interface.available_width(), 40.0));
                                if interface.add(button).clicked() {
                                    page = item;
                                }
                            }
                        });
                    });
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(24, 16))
                    .show(interface, |interface| {
                        interface.vertical(|interface| {
                            interface.set_width(width - navigation_width - 60.0);
                            interface.set_height(body_height - 32.0);
                            interface.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                            interface.label(RichText::new(page.label()).strong().size(25.0));
                            egui::ScrollArea::vertical()
                                .id_salt(page.label())
                                .auto_shrink([false, false])
                                .show(interface, |interface| draw_page(interface, page));
                        });
                    });
            });
            egui::Frame::new()
                .fill(surface_color())
                .corner_radius(egui::CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 16,
                    se: 16,
                })
                .inner_margin(egui::Margin::symmetric(22, 12))
                .show(interface, |interface| {
                    interface.set_width(width - 44.0);
                    interface
                        .with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |interface| {
                                interface
                                    .add(crate::ui::controls::primary_button("Готово"))
                                    .clicked()
                            },
                        )
                        .inner
                })
                .inner
        });
    (page, modal.inner || modal.should_close())
}

pub fn section(interface: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    let content_width = (interface.available_width() - 34.0).max(100.0);
    egui::Frame::new()
        .fill(surface_color())
        .corner_radius(11)
        .inner_margin(16)
        .show(interface, |interface| {
            interface.set_width(content_width);
            interface.spacing_mut().item_spacing.y = 10.0;
            interface.label(RichText::new(title).strong().size(17.0));
            content(interface);
        });
}

pub fn row<R>(
    interface: &mut egui::Ui,
    title: &str,
    description: &str,
    control: impl FnOnce(&mut egui::Ui, f32) -> R,
) -> R {
    let width = interface.available_width();
    let control_width = (width * 0.44).clamp(118.0, 224.0);
    interface
        .horizontal(|interface| {
            interface.spacing_mut().item_spacing.x = 12.0;
            interface.vertical(|interface| {
                interface.set_width((width - control_width - 12.0).max(100.0));
                interface.spacing_mut().item_spacing.y = 3.0;
                interface.label(RichText::new(title).strong());
                if !description.is_empty() {
                    interface.label(
                        RichText::new(description)
                            .color(muted_text_color())
                            .size(13.0),
                    );
                }
            });
            interface
                .vertical(|interface| {
                    interface.set_width(control_width);
                    control(interface, control_width)
                })
                .inner
        })
        .inner
}

pub fn toggle(interface: &mut egui::Ui, title: &str, checked: &mut bool) -> bool {
    let label = if *checked {
        "Включено"
    } else {
        "Выключено"
    };
    let text = RichText::new(label).strong().color(if *checked {
        rail_color()
    } else {
        muted_text_color()
    });
    let mut button = egui::Button::new(text)
        .min_size(egui::vec2(98.0, 32.0))
        .corner_radius(7);
    if *checked {
        button = button.fill(accent_color());
    }
    let response = interface.add(button);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            interface.is_enabled(),
            *checked,
            title,
        )
    });
    if response.clicked() {
        *checked = !*checked;
        true
    } else {
        false
    }
}
