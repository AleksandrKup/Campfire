use super::{
    media::ChatMediaPicker,
    preview_cache::{self, TextureCache},
};
use crate::{
    networking::{files, room::ChatMessage},
    ui::{controls, message_time, theme},
};
use eframe::egui::{self, RichText};
use std::path::Path;

const PAGE_SIZE: usize = 20;

#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Files,
    Images,
    Media,
}
impl Filter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "Все вложения",
            Self::Files => "Файлы",
            Self::Images => "Изображения PNG/JPEG",
            Self::Media => "Стикеры и эмодзи",
        }
    }
    fn accepts(self, message: &ChatMessage) -> bool {
        match self {
            Self::All => message.has_files() || message.media.is_some(),
            Self::Files => message.has_files(),
            Self::Images => message.files().any(is_image),
            Self::Media => message.media.is_some(),
        }
    }
}

fn is_image(attachment: &files::Attachment) -> bool {
    crate::media::image_preview::is_supported_name(&attachment.name)
}

#[derive(Clone, PartialEq, Eq)]
struct PreviewKey {
    attachment: files::Attachment,
    outgoing: bool,
    embedded: Option<String>,
}
#[derive(Default)]
pub struct RoomAttachments {
    open: bool,
    query: String,
    filter: Filter,
    page: usize,
    previews: TextureCache<PreviewKey>,
    matches: Vec<usize>,
    cached_query: String,
    cached_filter: Filter,
    cached_length: usize,
}
impl RoomAttachments {
    pub(crate) fn poll_previews(&mut self, context: &egui::Context) {
        self.previews.poll(context);
    }

    pub(crate) fn show_preview(
        &mut self,
        interface: &mut egui::Ui,
        root: &Path,
        attachment: &files::Attachment,
        message: &ChatMessage,
        own_id: &str,
    ) {
        if !is_image(attachment) {
            return;
        }
        let embedded = message.image_previews.get(&attachment.id);
        let outgoing = message.author == own_id;
        if let Some(cached) = self.previews.get_matching(|key| {
            &key.attachment == attachment
                && key.outgoing == outgoing
                && key.embedded.as_ref() == embedded
        }) {
            if let Some(texture) = cached {
                preview_cache::show_image(interface, texture);
            }
            return;
        }
        let next_row =
            egui::Rect::from_min_size(interface.next_widget_position(), egui::vec2(1.0, 24.0));
        if !interface.is_rect_visible(next_row) {
            return;
        }
        let key = PreviewKey {
            attachment: attachment.clone(),
            outgoing,
            embedded: embedded.cloned(),
        };
        let source = key.clone();
        let directory = root.to_path_buf();
        self.previews.request(interface.ctx(), key, move || {
            let attachment = &source.attachment;
            let local_copy = if outgoing {
                files::existing_outgoing(&directory, attachment)
            } else {
                files::existing_download(&directory, attachment)
            };
            local_copy
                .and_then(|path| {
                    crate::media::image_preview::load(&path, attachment.size, &attachment.sha256)
                })
                .or_else(|| {
                    source
                        .embedded
                        .as_deref()
                        .and_then(crate::chat::image_previews::decode)
                })
        });
        if embedded.is_some() {
            interface.spinner();
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn open(&mut self) {
        self.open = true;
    }
    pub fn reset_room(&mut self) {
        self.open = false;
        self.query.clear();
        self.filter = Filter::All;
        self.page = 0;
        self.matches.clear();
        self.cached_length = usize::MAX;
        self.previews.invalidate(|_| true);
    }
    pub fn invalidate_preview(&mut self, attachment_id: &str) {
        self.previews
            .invalidate(|key| key.attachment.id == attachment_id);
    }
    pub fn invalidate_messages(&mut self) {
        self.cached_length = usize::MAX;
    }
    pub fn show(
        &mut self,
        context: &egui::Context,
        messages: &[ChatMessage],
        media: &mut ChatMediaPicker,
        files_directory: &Path,
        own_id: &str,
    ) -> Option<crate::chat::MessageKey> {
        if !self.open {
            return None;
        }
        self.poll_previews(context);
        let mut chosen = None;
        let width = (context.content_rect().width() - 80.0).clamp(320.0, 740.0);
        let modal = crate::ui::dialog::modal(egui::Id::new("room_attachments"))
            .frame(crate::ui::dialog::frame(20))
            .show(context, |interface| {
                interface.set_width(width);
                interface.heading("Вложения комнаты");
                interface.horizontal(|interface| {
                    if interface
                        .add(
                            egui::TextEdit::singleline(&mut self.query)
                                .hint_text("Название файла или имя отправителя")
                                .desired_width((width - 150.0).max(140.0)),
                        )
                        .changed()
                    {
                        self.page = 0;
                    }
                    if interface.button("Обновить").clicked() {
                        self.previews.invalidate(|_| true);
                    }
                });
                interface.horizontal_wrapped(|interface| {
                    for filter in [Filter::All, Filter::Files, Filter::Images, Filter::Media] {
                        if interface
                            .selectable_value(&mut self.filter, filter, filter.label())
                            .changed()
                        {
                            self.page = 0;
                        }
                    }
                });
                if self.cached_length != messages.len()
                    || self.cached_filter != self.filter
                    || self.cached_query != self.query
                {
                    self.matches = matching(messages, self.filter, &self.query);
                    self.cached_length = messages.len();
                    self.cached_filter = self.filter;
                    self.cached_query.clone_from(&self.query);
                }
                let page_count = self.matches.len().div_ceil(PAGE_SIZE).max(1);
                self.page = self.page.min(page_count - 1);
                interface.small(format!(
                    "Найдено: {} · Страница {} из {}",
                    self.matches.len(),
                    self.page + 1,
                    page_count,
                ));
                egui::ScrollArea::vertical()
                    .id_salt(("room_attachment_rows", self.page, self.filter as u8))
                    .max_height((context.content_rect().height() - 300.0).clamp(110.0, 500.0))
                    .show(interface, |interface| {
                        if self.matches.is_empty() {
                            interface.label("Вложений по этому запросу пока нет");
                        }
                        let start = self.page * PAGE_SIZE;
                        let end = (start + PAGE_SIZE).min(self.matches.len());
                        for position in start..end {
                            let index = self.matches[position];
                            let message = &messages[index];
                            egui::Frame::new()
                                .fill(theme::surface_color())
                                .corner_radius(8)
                                .inner_margin(10)
                                .show(interface, |interface| {
                                interface.set_width(width - 32.0);
                                let date = message_time::format_local_date_time(
                                    message.timestamp,
                                    jiff::tz::TimeZone::system(),
                                );
                                interface.label(
                                    RichText::new(format!("{} · {date}", message.name))
                                        .color(theme::muted_text_color())
                                        .size(12.0),
                                );
                                for attachment in message.files() {
                                    if self.filter == Filter::Images && !is_image(attachment) { continue; }
                                    let name: String = attachment.name.chars().take(120).collect();
                                    interface.add(
                                        egui::Label::new(RichText::new(name).strong()).wrap(),
                                    );
                                    interface.small(crate::ui::file_transfer::format_bytes(
                                        attachment.size,
                                    ));
                                    if is_image(attachment) && self.filter != Filter::Files {
                                        self.show_preview(
                                            interface,
                                            files_directory,
                                            attachment,
                                            message, own_id,
                                        );
                                    }
                                }
                                if let Some(embedded) = &message.media {
                                    media.show_message(interface, &crate::chat::MessageKey::from(message), embedded);
                                    interface.small(embedded.name());
                                }
                                if interface.small_button("К сообщению").clicked() {
                                    chosen = Some(crate::chat::MessageKey::from(message));
                                }
                            });
                            interface.add_space(6.0);
                        }
                    });
                interface.horizontal(|interface| {
                    if interface
                        .add_enabled(self.page > 0, egui::Button::new("Предыдущая"))
                        .clicked()
                    {
                        self.page -= 1;
                    }
                    if interface
                        .add_enabled(self.page + 1 < page_count, egui::Button::new("Следующая"))
                        .clicked()
                    {
                        self.page += 1;
                    }
                });
                interface.small("Показаны вложения из локальной истории этой комнаты. Файл скачивается из сообщения.");
                interface.add(controls::primary_button("Закрыть")).clicked()
            });
        if modal.inner || modal.should_close() || chosen.is_some() {
            self.open = false;
        }
        chosen
    }
}

fn matching(messages: &[ChatMessage], filter: Filter, query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let terms: Vec<_> = query.split_whitespace().collect();
    messages
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(index, message)| {
            if message.is_deleted() || !filter.accepts(message) {
                return None;
            }
            let searchable = format!(
                "{} {} {}",
                message.name,
                message.file_names(),
                message
                    .media
                    .as_ref()
                    .map(|media| media.name())
                    .unwrap_or_default()
            )
            .to_lowercase();
            terms
                .iter()
                .all(|term| searchable.contains(term))
                .then_some(index)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gallery_filters_current_history_and_keeps_newest_first() {
        let messages: Vec<ChatMessage> = ["photo.PNG", "archive.zip", "other.JpEg"].into_iter().enumerate().map(|(index, name)| {
            serde_json::from_value(serde_json::json!({"id": format!("message-{index}"), "author":"peer", "name": if index == 2 {"Друг"} else {"Тест"}, "text":"", "timestamp":1,
                "attachment":{"id":format!("file-{index}"),"name":name,"size":5,"sha256":"0".repeat(64)}})).unwrap()
        }).collect();
        assert_eq!(matching(&messages, Filter::All, ""), vec![2, 1, 0]);
        assert_eq!(matching(&messages, Filter::Images, ""), vec![2, 0]);
        assert_eq!(matching(&messages, Filter::Files, "ДРУГ jpeg"), vec![2]);
        assert!(matching(&messages, Filter::Media, "").is_empty());
        assert!(matching(&messages[..1], Filter::All, "other").is_empty());
    }
}
