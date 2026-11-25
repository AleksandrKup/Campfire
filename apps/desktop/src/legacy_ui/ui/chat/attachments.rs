use super::{
    media::ChatMediaPicker,
    preview_cache::{self, TextureCache},
};
use crate::localization::tr;
use crate::{
    chat::{ChatMessage, attachments::Attachment},
    history::{DesktopHistory, HistoryService},
    networking::files,
    ui::{controls, message_time, theme},
};
use eframe::egui::{self, RichText};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, mpsc},
};

const PAGE_SIZE: usize = 20;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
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
            Self::All => tr!(all_attachments),
            Self::Files => tr!(files),
            Self::Images => tr!(png_jpeg_images),
            Self::Media => tr!(stickers_and_emoji),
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

fn is_image(attachment: &Attachment) -> bool {
    crate::media::image_preview::is_supported_name(&attachment.name)
}

#[derive(Clone, PartialEq, Eq)]
struct PreviewKey {
    attachment: Attachment,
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
    archive: Option<(ArchiveQuery, ArchivePage)>,
    archive_worker: Option<(ArchiveQuery, mpsc::Receiver<anyhow::Result<ArchivePage>>)>,
    archive_error: Option<(ArchiveQuery, String)>,
    archive_revision: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct ArchiveQuery {
    room: String,
    query: String,
    filter: Filter,
    page: usize,
    revision: u64,
}

struct ArchivePage {
    total: usize,
    messages: Arc<[ChatMessage]>,
}
impl RoomAttachments {
    pub(crate) fn poll_previews(&mut self, context: &egui::Context) {
        self.previews.poll(context);
    }

    pub(crate) fn show_preview(
        &mut self,
        interface: &mut egui::Ui,
        root: &Path,
        attachment: &Attachment,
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
                        .and_then(crate::media::image_preview::decode_attachment_thumbnail)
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
        if !self.open {
            self.invalidate_messages();
        }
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
        self.invalidate_messages();
    }
    pub fn invalidate_preview(&mut self, attachment_id: &str) {
        self.previews
            .invalidate(|key| key.attachment.id == attachment_id);
    }

    #[cfg(all(test, windows))]
    pub(crate) fn has_preview_texture(&mut self, attachment_id: &str) -> bool {
        self.previews
            .get_matching(|key| key.attachment.id == attachment_id)
            .flatten()
            .is_some()
    }

    pub fn invalidate_messages(&mut self) {
        self.cached_length = usize::MAX;
        self.archive = None;
        self.archive_error = None;
        self.archive_revision = self.archive_revision.wrapping_add(1);
    }

    fn archive_page(
        &mut self,
        context: &egui::Context,
        storage: &HistoryService,
        room: &str,
    ) -> bool {
        let query = ArchiveQuery {
            room: room.into(),
            query: self.query.clone(),
            filter: self.filter,
            page: self.page,
            revision: self.archive_revision,
        };
        if let Some((current, worker)) = &self.archive_worker {
            let result = match worker.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(anyhow::anyhow!(tr!(loading_attachments_was_interrupted)))
                }
            };
            if current == &query {
                match result {
                    Ok(page) => self.archive = Some((query.clone(), page)),
                    Err(error) => self.archive_error = Some((query.clone(), error.to_string())),
                }
            }
            self.archive_worker = None;
        }
        if self
            .archive
            .as_ref()
            .is_some_and(|(cached, _)| cached == &query)
        {
            return true;
        }
        if self
            .archive_error
            .as_ref()
            .is_some_and(|(cached, _)| cached == &query)
        {
            return false;
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let storage = storage.clone();
        let request = query.clone();
        let repaint = context.clone();
        std::thread::spawn(move || {
            let _ = sender.send(read_archive_page(storage.as_ref(), &request));
            repaint.request_repaint();
        });
        self.archive_worker = Some((query, receiver));
        false
    }
    pub fn show(
        &mut self,
        context: &egui::Context,
        messages: &[ChatMessage],
        media: &mut ChatMediaPicker,
        files_directory: &Path,
        own_id: &str,
        history: Option<(&HistoryService, &str)>,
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
                interface.heading(tr!(room_attachments));
                interface.horizontal(|interface| {
                    if interface
                        .add(
                            egui::TextEdit::singleline(&mut self.query)
                                .hint_text(tr!(file_name_or_sender))
                                .desired_width((width - 150.0).max(140.0)),
                        )
                        .changed()
                    {
                        self.page = 0;
                    }
                    if interface.button(tr!(refresh)).clicked() {
                        self.previews.invalidate(|_| true);
                        self.invalidate_messages();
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
                if let Some((storage, room)) = history {
                    if !self.archive_page(context, storage, room) {
                        if let Some((_, error)) = &self.archive_error {
                            interface.label(error);
                        } else {
                            interface.spinner();
                        }
                        return interface
                            .add(controls::primary_button(tr!(close)))
                            .clicked();
                    }
                } else if self.cached_length != messages.len()
                    || self.cached_filter != self.filter
                    || self.cached_query != self.query
                {
                    self.matches = matching(messages, self.filter, &self.query);
                    self.cached_length = messages.len();
                    self.cached_filter = self.filter;
                    self.cached_query.clone_from(&self.query);
                }
                let total = if history.is_some() {
                    self.archive.as_ref().map_or(0, |(_, page)| page.total)
                } else {
                    self.matches.len()
                };
                let page_count = total.div_ceil(PAGE_SIZE).max(1);
                self.page = self.page.min(page_count - 1);
                interface.small(tr!(results_page_of, total, self.page + 1, page_count,));
                egui::ScrollArea::vertical()
                    .id_salt(("room_attachment_rows", self.page, self.filter as u8))
                    .max_height((context.content_rect().height() - 300.0).clamp(110.0, 500.0))
                    .show(interface, |interface| {
                        if total == 0 {
                            interface.label(tr!(no_attachments_match_your_search));
                        }
                        let archived = history.and_then(|_| {
                            self.archive.as_ref().map(|(_, page)| page.messages.clone())
                        });
                        let displayed: Vec<_> = if let Some(archived) = &archived {
                            archived.iter().collect()
                        } else {
                            self.matches
                                .iter()
                                .skip(self.page * PAGE_SIZE)
                                .take(PAGE_SIZE)
                                .map(|&index| &messages[index])
                                .collect()
                        };
                        for message in displayed {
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
                                        if self.filter == Filter::Images && !is_image(attachment) {
                                            continue;
                                        }
                                        let name: String =
                                            attachment.name.chars().take(120).collect();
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
                                                message,
                                                own_id,
                                            );
                                        }
                                    }
                                    if let Some(embedded) = &message.media {
                                        media.show_message(
                                            interface,
                                            &crate::chat::MessageKey::from(message),
                                            embedded,
                                        );
                                        interface.small(embedded.name());
                                    }
                                    if interface.small_button(tr!(go_to_message)).clicked() {
                                        chosen = Some(crate::chat::MessageKey::from(message));
                                    }
                                });
                            interface.add_space(6.0);
                        }
                    });
                interface.horizontal(|interface| {
                    if interface
                        .add_enabled(self.page > 0, egui::Button::new(tr!(previous)))
                        .clicked()
                    {
                        self.page -= 1;
                    }
                    if interface
                        .add_enabled(self.page + 1 < page_count, egui::Button::new(tr!(next)))
                        .clicked()
                    {
                        self.page += 1;
                    }
                });
                interface.small(tr!(this_list_shows_attachments_in_this_room_s_local));
                interface
                    .add(controls::primary_button(tr!(close)))
                    .clicked()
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
        .filter_map(|(index, message)| matches_query(message, filter, &terms).then_some(index))
        .collect()
}

fn matches_query(message: &ChatMessage, filter: Filter, terms: &[&str]) -> bool {
    if message.is_deleted() || !filter.accepts(message) {
        return false;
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
    terms.iter().all(|term| searchable.contains(term))
}

fn read_archive_page(
    storage: &dyn DesktopHistory,
    query: &ArchiveQuery,
) -> anyhow::Result<ArchivePage> {
    let words = query.query.to_lowercase();
    let terms: Vec<_> = words.split_whitespace().collect();
    let mut tail = VecDeque::with_capacity(PAGE_SIZE);
    let mut total = 0usize;
    storage
        .visit(&query.room, &mut |record| {
            if matches_query(&record.message, query.filter, &terms) {
                total += 1;
                if query.page == 0 {
                    if tail.len() == PAGE_SIZE {
                        tail.pop_front();
                    }
                    tail.push_back(record.message);
                }
            }
        })
        .map_err(anyhow::Error::from_boxed)?;
    if query.page != 0 {
        let end = total.saturating_sub(query.page.saturating_mul(PAGE_SIZE));
        let start = end.saturating_sub(PAGE_SIZE);
        let mut ordinal = 0;
        storage
            .visit(&query.room, &mut |record| {
                if matches_query(&record.message, query.filter, &terms) {
                    if (start..end).contains(&ordinal) {
                        tail.push_back(record.message);
                    }
                    ordinal += 1;
                }
            })
            .map_err(anyhow::Error::from_boxed)?;
    }
    Ok(ArchivePage {
        total,
        messages: tail.into_iter().rev().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archived_attachment_search_keeps_only_the_selected_page() {
        let directory = crate::storage::test_fixture_root().join(format!(
            "attachment-history-{}",
            crate::identifiers::random_id(),
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let room = "c".repeat(64);
        let storage = crate::history::HistoryStorage::new(directory);
        for index in 0..43 {
            let message = serde_json::from_value(serde_json::json!({
                "id": format!("message-{index}"), "author":"peer", "name":"Тест",
                "text":"", "timestamp":index,
                "attachment":{"id":format!("file-{index}"),"name":"image.png","size":8,"sha256":"0".repeat(64)}
            })).unwrap();
            storage.append(&room, &message, index).unwrap();
        }
        let mut query = ArchiveQuery {
            room,
            query: "image".into(),
            filter: Filter::Images,
            page: 0,
            revision: 0,
        };
        let newest = read_archive_page(&storage, &query).unwrap();
        assert_eq!(newest.total, 43);
        assert_eq!(newest.messages.len(), PAGE_SIZE);
        assert_eq!(newest.messages[0].id, "message-42");
        query.page = 2;
        let oldest = read_archive_page(&storage, &query).unwrap();
        assert_eq!(oldest.total, 43);
        assert_eq!(
            oldest
                .messages
                .iter()
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>(),
            ["message-2", "message-1", "message-0"]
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
