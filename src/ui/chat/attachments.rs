use super::media::ChatMediaPicker;
use crate::{
    networking::{files, room::ChatMessage},
    ui::{controls, message_time, theme},
};
use eframe::egui::{self, RichText};
use std::{collections::VecDeque, path::Path, sync::mpsc};

const PAGE_SIZE: usize = 20;
const CACHE_SIZE: usize = 24;
const MAX_WORKERS: usize = 2;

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
            Self::All => message.attachment.is_some() || message.media.is_some(),
            Self::Files => message.attachment.is_some(),
            Self::Images => message.attachment.as_ref().is_some_and(is_image),
            Self::Media => message.media.is_some(),
        }
    }
}

fn is_image(attachment: &files::Attachment) -> bool {
    Path::new(&attachment.name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

#[derive(Clone, PartialEq, Eq)]
struct PreviewKey {
    attachment: files::Attachment,
    outgoing: bool,
}
struct PendingPreview {
    key: PreviewKey,
    result: mpsc::Receiver<Option<image::RgbaImage>>,
    discard: bool,
}
#[derive(Default)]
struct Previews {
    ready: VecDeque<(PreviewKey, Option<egui::TextureHandle>)>,
    pending: Vec<PendingPreview>,
}
impl Previews {
    fn invalidate(&mut self, attachment_id: Option<&str>) {
        self.ready
            .retain(|(key, _)| attachment_id.is_some_and(|id| id != key.attachment.id));
        for job in &mut self.pending {
            if attachment_id.is_none_or(|id| id == job.key.attachment.id) {
                job.discard = true;
            }
        }
    }
    fn poll(&mut self, context: &egui::Context) {
        let mut index = 0;
        while index < self.pending.len() {
            let result = match self.pending[index].result.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            let job = self.pending.swap_remove(index);
            if job.discard {
                continue;
            }
            let texture = result.map(|image| {
                let pixels = egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                );
                context.load_texture("attachment-preview", pixels, egui::TextureOptions::LINEAR)
            });
            self.ready.push_back((job.key, texture));
            if self.ready.len() > CACHE_SIZE {
                self.ready.pop_front();
            }
        }
    }
    fn show(
        &mut self,
        interface: &mut egui::Ui,
        root: &Path,
        attachment: &files::Attachment,
        outgoing: bool,
    ) {
        let key = PreviewKey {
            attachment: attachment.clone(),
            outgoing,
        };
        if let Some(index) = self.ready.iter().position(|(cached, _)| cached == &key) {
            let entry = self.ready.remove(index).unwrap();
            if let Some(texture) = &entry.1 {
                interface.add(egui::Image::new(texture).max_size(egui::vec2(256.0, 160.0)));
            } else {
                interface.small("Предпросмотр недоступен. Скачайте файл в чате и обновите список.");
            }
            self.ready.push_back(entry);
            return;
        }
        if self.pending.len() < MAX_WORKERS && !self.pending.iter().any(|job| job.key == key) {
            let (sender, receiver) = mpsc::channel();
            let directory = root.to_path_buf();
            let expected = attachment.clone();
            let repaint = interface.ctx().clone();
            let _ = std::thread::Builder::new()
                .name("campfire-image-preview".into())
                .spawn(move || {
                    let path = if outgoing {
                        files::existing_outgoing(&directory, &expected)
                    } else {
                        files::existing_download(&directory, &expected)
                    };
                    let image = path.and_then(|path| {
                        crate::media::image_preview::load(&path, expected.size, &expected.sha256)
                    });
                    let _ = sender.send(image);
                    repaint.request_repaint();
                });
            self.pending.push(PendingPreview {
                key,
                result: receiver,
                discard: false,
            });
        }
        interface.horizontal(|interface| {
            interface.spinner();
            interface.small("Готовим предпросмотр…");
        });
    }
}

#[derive(Default)]
pub struct RoomAttachments {
    open: bool,
    query: String,
    filter: Filter,
    page: usize,
    previews: Previews,
    matches: Vec<usize>,
    cached_query: String,
    cached_filter: Filter,
    cached_length: usize,
}
impl RoomAttachments {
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
        self.previews.invalidate(None);
    }
    pub fn downloaded(&mut self, attachment_id: &str) {
        self.previews.invalidate(Some(attachment_id));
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
        self.previews.poll(context);
        let mut chosen = None;
        let width = (context.content_rect().width() - 80.0).clamp(320.0, 740.0);
        let modal = egui::Modal::new(egui::Id::new("room_attachments"))
            .frame(
                egui::Frame::new()
                    .fill(theme::background_color())
                    .corner_radius(14)
                    .inner_margin(20),
            )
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
                        self.previews.invalidate(None);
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
                        for &index in self.matches.iter().skip(self.page * PAGE_SIZE).take(PAGE_SIZE) {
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
                                if let Some(attachment) = &message.attachment {
                                    let name: String = attachment.name.chars().take(120).collect();
                                    interface.add(
                                        egui::Label::new(RichText::new(name).strong()).wrap(),
                                    );
                                    interface.small(crate::ui::file_transfer::format_bytes(
                                        attachment.size,
                                    ));
                                    if is_image(attachment) && self.filter != Filter::Files {
                                        self.previews.show(
                                            interface,
                                            files_directory,
                                            attachment,
                                            message.author == own_id,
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
        if !self.previews.pending.is_empty() {
            context.request_repaint_after(std::time::Duration::from_millis(100));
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
                message
                    .attachment
                    .as_ref()
                    .map(|file| file.name.as_str())
                    .unwrap_or_default(),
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
    fn a_preview_started_before_download_cannot_hide_the_downloaded_image() {
        let key = PreviewKey {
            attachment: files::Attachment {
                id: "image".into(),
                name: "photo.png".into(),
                size: 1,
                sha256: "0".repeat(64),
            },
            outgoing: false,
        };
        let (stale_sender, stale_receiver) = mpsc::channel();
        let mut cache = Previews::default();
        cache.pending.push(PendingPreview {
            key: key.clone(),
            result: stale_receiver,
            discard: false,
        });
        cache.invalidate(Some("image"));
        stale_sender.send(None).unwrap();
        let context = egui::Context::default();
        cache.poll(&context);
        assert!(cache.ready.is_empty());
        assert!(cache.pending.is_empty());
        let (fresh_sender, fresh_receiver) = mpsc::channel();
        cache.pending.push(PendingPreview {
            key,
            result: fresh_receiver,
            discard: false,
        });
        fresh_sender
            .send(Some(image::RgbaImage::new(2, 1)))
            .unwrap();
        cache.poll(&context);
        assert_eq!(
            cache.ready.front().unwrap().1.as_ref().unwrap().size(),
            [2, 1]
        );
    }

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
