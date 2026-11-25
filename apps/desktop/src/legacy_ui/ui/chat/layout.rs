use super::formatting;
use crate::localization::tr;
use crate::{chat::ChatMessage, ui::theme};
pub(crate) use campfire_application::profile::preferences::ChatDensity;
use eframe::egui::{self, RichText};

pub fn show_message(
    interface: &mut egui::Ui,
    density: ChatDensity,
    message: &ChatMessage,
    can_reply: bool,
    mention_names: &std::collections::HashMap<String, String>,
    draw_avatar: impl FnOnce(&mut egui::Ui),
    draw_attachments: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut time = crate::ui::message_time::format_message_time(
        message.timestamp,
        jiff::tz::TimeZone::system(),
    );
    if message.revision.is_some() && !message.is_deleted() {
        time.push_str(tr!(edited));
    }
    let text = if message.is_deleted() {
        Some(tr!(message_deleted_2))
    } else {
        (!message.text.is_empty()
            && message
                .media
                .as_ref()
                .is_none_or(|media| message.text != media.fallback()))
        .then_some(message.text.as_str())
    };
    let mut reply_requested = false;
    match density {
        ChatDensity::Comfortable => {
            interface.horizontal_top(|interface| {
                draw_avatar(interface);
                interface.vertical(|interface| {
                    interface.horizontal_wrapped(|interface| {
                        reply_requested = header(interface, &message.name, &time, can_reply);
                    });
                    if let Some(text) = text {
                        show_text(interface, text, message.is_deleted(), mention_names);
                    }
                    if !message.is_deleted() {
                        draw_attachments(interface);
                    }
                });
            });
        }
        ChatDensity::Compact => {
            interface.vertical(|interface| {
                interface.spacing_mut().item_spacing.y = 2.0;
                interface.horizontal_wrapped(|interface| {
                    reply_requested = header(interface, &message.name, &time, can_reply);
                    if let Some(inline_text) = text.filter(|text| !text.contains('\n')) {
                        show_text(interface, inline_text, message.is_deleted(), mention_names);
                    }
                });
                if let Some(multiline_text) = text.filter(|text| text.contains('\n')) {
                    show_text(
                        interface,
                        multiline_text,
                        message.is_deleted(),
                        mention_names,
                    );
                }
                if !message.is_deleted() {
                    draw_attachments(interface);
                }
            });
        }
    }
    reply_requested
}

fn show_text(
    interface: &mut egui::Ui,
    text: &str,
    deleted: bool,
    mention_names: &std::collections::HashMap<String, String>,
) {
    if deleted {
        interface.label(
            RichText::new(text)
                .italics()
                .color(theme::muted_text_color()),
        );
    } else {
        formatting::show_with_mentions(interface, text, mention_names);
    }
}

fn header(interface: &mut egui::Ui, name: &str, time: &str, can_reply: bool) -> bool {
    interface.label(RichText::new(name).strong());
    interface.label(
        RichText::new(time)
            .size(11.0)
            .color(theme::muted_text_color()),
    );
    can_reply && crate::ui::chat::replies::reply_button(interface)
}
