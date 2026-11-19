use crate::{network::ChatMessage, ui_bits};
use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyReference {
    author: String,
    message_id: String,
}

impl ReplyReference {
    pub fn to_message(message: &ChatMessage) -> Self {
        Self {
            author: message.author.clone(),
            message_id: message.id.clone(),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.author.len() <= 64
            && self.author.parse::<iroh::EndpointId>().is_ok()
            && crate::files::valid_id(&self.message_id)
    }

    pub fn key(&self) -> (&str, &str) {
        (&self.author, &self.message_id)
    }

    pub fn points_to(&self, author: &str, message_id: &str) -> bool {
        self.key() == (author, message_id)
    }
}

pub fn read_reference<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ReplyReference>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value::<ReplyReference>(value)
        .ok()
        .filter(ReplyReference::is_valid))
}

pub fn reply_button(interface: &mut egui::Ui) -> bool {
    interface
        .add(
            egui::Button::new(RichText::new("↶").color(ui_bits::MUTED))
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
                    .fill(ui_bits::SURFACE),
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
