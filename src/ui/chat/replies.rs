use crate::{networking::room::ChatMessage, ui::theme};
use eframe::egui::{self, RichText};

pub fn reply_button(interface: &mut egui::Ui) -> bool {
    interface
        .add(
            egui::Button::new(RichText::new("Ответить").color(theme::muted_text_color()))
                .small()
                .frame_when_inactive(false),
        )
        .on_hover_text("Ответить")
        .clicked()
}

pub fn show_original(interface: &mut egui::Ui, original: Option<&ChatMessage>) -> bool {
    if let Some(original) = original {
        interface
            .add(
                egui::Button::new(RichText::new(summary(original)).size(12.0))
                    .truncate()
                    .fill(theme::surface_color()),
            )
            .on_hover_text("Перейти к исходному сообщению")
            .clicked()
    } else {
        interface.small("Исходное сообщение недоступно");
        false
    }
}

pub fn show_draft(interface: &mut egui::Ui, original: Option<&ChatMessage>) -> bool {
    interface
        .horizontal(|interface| {
            let cancel = interface
                .add(egui::Button::new("×").small().frame_when_inactive(false))
                .on_hover_text("Отменить ответ · Esc")
                .clicked();
            let label = original
                .map(|message| format!("Ответ на {}", summary(message)))
                .unwrap_or_else(|| "Ответ на сообщение".into());
            interface.add(egui::Label::new(RichText::new(label).size(12.0)).truncate());
            cancel
        })
        .inner
}

fn summary(message: &ChatMessage) -> String {
    if message.is_deleted() {
        return format!("{} · Сообщение удалено", message.name);
    }
    let fallback = message
        .attachment
        .as_ref()
        .map(|attachment| attachment.name.as_str())
        .unwrap_or("Сообщение");
    let preview = message
        .text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or(fallback);
    let preview: String = preview.chars().take(96).collect();
    format!("{} · {preview}", message.name)
}
