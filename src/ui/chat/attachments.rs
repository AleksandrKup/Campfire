use super::{media::ChatMediaPicker, preview_cache::TextureCache};
use crate::localization::tr;
use crate::{
    networking::{files, room::ChatMessage},
    ui::{controls, message_time, theme},
};
use eframe::egui::{self, RichText};
use std::{
    collections::{HashMap, VecDeque},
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

fn is_image(attachment: &files::Attachment) -> bool {
    crate::media::image_preview::is_supported_name(&attachment.name)
}

fn fit_inline_image(original: egui::Vec2, max_width: f32) -> egui::Vec2 {
    original * (max_width / original.x).min(260.0 / original.y).min(1.0)
}

#[derive(Clone, PartialEq, Eq)]
struct ImageSource {
    attachment: files::Attachment,
    outgoing: bool,
}

impl ImageSource {
    fn local_copy(&self, root: &Path) -> Option<std::path::PathBuf> {
        if self.outgoing {
            files::existing_outgoing(root, &self.attachment)
        } else {
            files::existing_download(root, &self.attachment)
        }
    }
}

#[derive(Default)]
pub struct RoomAttachments {
    open: bool,
    query: String,
    filter: Filter,
    page: usize,
    image_viewer: Option<ImageSource>,
    inline_images: TextureCache<ImageSource, 12>,
    inline_image_sizes: HashMap<String, egui::Vec2>,
    opened_image: TextureCache<ImageSource, 1>,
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
    pub(crate) fn poll_inline_images(&mut self, context: &egui::Context) {
        self.inline_images.poll(context);
    }

    pub(crate) fn show_inline_image(
        &mut self,
        interface: &mut egui::Ui,
        root: &Path,
        attachment: &files::Attachment,
        outgoing: bool,
    ) {
        if !is_image(attachment) {
            return;
        }
        let max_width = interface.available_width().clamp(1.0, 360.0);
        let size = self
            .inline_image_sizes
            .get(&attachment.id)
            .map(|&original| fit_inline_image(original, max_width));
        let row = egui::Rect::from_min_size(
            interface.next_widget_position(),
            size.unwrap_or(egui::vec2(1.0, 24.0)),
        );
        if !interface.is_rect_visible(row) {
            if let Some(size) = size {
                interface.allocate_space(size);
            }
            return;
        }
        let source = ImageSource {
            attachment: attachment.clone(),
            outgoing,
        };
        match self.inline_images.get(&source) {
            Some(Some(texture)) => {
                let original = *self
                    .inline_image_sizes
                    .entry(attachment.id.clone())
                    .or_insert_with(|| texture.size_vec2());
                let image = interface
                    .add(
                        egui::Image::new(texture)
                            .fit_to_exact_size(fit_inline_image(original, max_width))
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_text(tr!(open_image))
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                image.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        image.enabled(),
                        tr!(open_image),
                    )
                });
                crate::ui::keyboard::focus_outline(interface, &image, 4.0, theme::accent_color());
                if image.clicked() {
                    self.opened_image.invalidate(|_| true);
                    self.image_viewer = Some(source);
                }
            }
            cached => {
                // A render texture can leave the LRU while the row still
                // participates in the virtual timeline.
                if let Some(size) = size {
                    interface.allocate_space(size);
                }
                if cached.is_none()
                    && !self.inline_images.is_pending(&source)
                    && let Some(path) = source.local_copy(root)
                {
                    self.inline_images.request(interface.ctx(), source, {
                        let size = attachment.size;
                        let sha256 = attachment.sha256.clone();
                        move || crate::media::image_preview::load_for_chat(&path, size, &sha256)
                    });
                }
            }
        }
    }

    pub(crate) fn show_image_link(
        &mut self,
        interface: &mut egui::Ui,
        root: &Path,
        attachment: &files::Attachment,
        outgoing: bool,
        label: &str,
    ) -> bool {
        if !is_image(attachment) {
            return false;
        }
        let source = ImageSource {
            attachment: attachment.clone(),
            outgoing,
        };
        if source.local_copy(root).is_none() {
            return false;
        }
        if interface
            .link(label)
            .on_hover_text(tr!(open_image))
            .clicked()
        {
            self.image_viewer = Some(source);
            self.opened_image.invalidate(|_| true);
        }
        true
    }

    pub fn image_viewer_is_open(&self) -> bool {
        self.image_viewer.is_some()
    }

    pub fn show_image_viewer(&mut self, context: &egui::Context, root: &Path) {
        self.opened_image.poll(context);
        let Some(source) = &self.image_viewer else {
            return;
        };
        let image = self.opened_image.get(source);
        let loading = image.is_none();
        let dialog = crate::ui::dialog::modal(egui::Id::new("chat_image_viewer")).show(
            context,
            |interface| {
                let bounds = context.content_rect().size();
                let width = (bounds.x - 80.0).clamp(1.0, 1120.0);
                let height = (bounds.y - 160.0).clamp(1.0, 820.0);
                interface.set_width(width);
                let close =
                    crate::ui::dialog::title_with_close(interface, width, &source.attachment.name)
                        .clicked();
                interface.vertical_centered(|interface| match image {
                    Some(Some(texture)) => {
                        interface.add(
                            egui::Image::new(texture)
                                .fit_to_exact_size(egui::vec2(width, height))
                                .maintain_aspect_ratio(true),
                        );
                    }
                    Some(None) => {
                        interface.label(tr!(could_not_open_image));
                    }
                    None => {
                        interface.spinner();
                    }
                });
                close
            },
        );
        if dialog.inner || dialog.should_close() {
            self.image_viewer = None;
            self.opened_image.invalidate(|_| true);
        } else if loading && !self.opened_image.is_pending(source) {
            let source = source.clone();
            let directory = root.to_path_buf();
            self.opened_image.request(context, source.clone(), move || {
                let path = source.local_copy(&directory)?;
                let file = source.attachment;
                crate::media::image_preview::load_for_viewer(&path, file.size, &file.sha256)
            });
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
        self.inline_images.invalidate(|_| true);
        self.inline_image_sizes.clear();
        self.image_viewer = None;
        self.opened_image.invalidate(|_| true);
        self.invalidate_messages();
    }
    pub fn forget_image(&mut self, attachment_id: &str) {
        self.invalidate_inline_image(attachment_id);
        if self
            .image_viewer
            .as_ref()
            .is_some_and(|source| source.attachment.id == attachment_id)
        {
            self.image_viewer = None;
            self.opened_image.invalidate(|_| true);
        }
    }

    pub fn invalidate_inline_image(&mut self, attachment_id: &str) {
        self.inline_image_sizes.remove(attachment_id);
        self.inline_images
            .invalidate(|source| source.attachment.id == attachment_id);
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
        storage: &crate::history::HistoryStorage,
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
            let _ = sender.send(read_archive_page(&storage, &request));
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
        history: Option<(&crate::history::HistoryStorage, &str)>,
    ) -> Option<crate::chat::MessageKey> {
        if !self.open {
            return None;
        }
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
                                        if self.filter == Filter::Files
                                            || !self.show_image_link(
                                                interface,
                                                files_directory,
                                                attachment,
                                                message.author == own_id,
                                                &name,
                                            )
                                        {
                                            interface.add(
                                                egui::Label::new(RichText::new(name).strong())
                                                    .wrap(),
                                            );
                                        }
                                        interface.small(crate::ui::file_transfer::format_bytes(
                                            attachment.size,
                                        ));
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
    storage: &crate::history::HistoryStorage,
    query: &ArchiveQuery,
) -> anyhow::Result<ArchivePage> {
    let words = query.query.to_lowercase();
    let terms: Vec<_> = words.split_whitespace().collect();
    let mut tail = VecDeque::with_capacity(PAGE_SIZE);
    let mut total = 0usize;
    storage.visit(&query.room, |record| {
        if matches_query(&record.message, query.filter, &terms) {
            total += 1;
            if query.page == 0 {
                if tail.len() == PAGE_SIZE {
                    tail.pop_front();
                }
                tail.push_back(record.message);
            }
        }
    })?;
    if query.page != 0 {
        let end = total.saturating_sub(query.page.saturating_mul(PAGE_SIZE));
        let start = end.saturating_sub(PAGE_SIZE);
        let mut ordinal = 0;
        storage.visit(&query.room, |record| {
            if matches_query(&record.message, query.filter, &terms) {
                if (start..end).contains(&ordinal) {
                    tail.push_back(record.message);
                }
                ordinal += 1;
            }
        })?;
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
    fn an_inline_image_keeps_its_height_outside_the_viewport_and_after_texture_eviction() {
        use std::time::{Duration, Instant};

        fn row_height(
            context: &egui::Context,
            attachments: &mut RoomAttachments,
            attachment: &files::Attachment,
            clipped: bool,
        ) -> f32 {
            let mut height = 0.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1920.0, 1032.0),
                )),
                ..Default::default()
            };
            let mut output = context.run_ui(input, |interface| {
                let start = interface.next_widget_position().y;
                if clipped {
                    let mut clip = interface.clip_rect();
                    clip.min.y = start + 400.0;
                    interface.set_clip_rect(clip);
                }
                attachments.show_inline_image(
                    interface,
                    &crate::storage::test_fixture_root(),
                    attachment,
                    false,
                );
                height = interface.next_widget_position().y - start;
            });
            output.textures_delta.clear();
            height
        }

        let context = egui::Context::default();
        let mut attachments = RoomAttachments::default();
        let attachment = files::Attachment {
            id: "virtual-preview-size".into(),
            name: "inline-picture.png".into(),
            size: 100,
            sha256: "0".repeat(64),
        };
        let source = ImageSource {
            attachment: attachment.clone(),
            outgoing: false,
        };
        assert!(
            attachments
                .inline_images
                .request(&context, source.clone(), || {
                    Some(image::RgbaImage::from_pixel(
                        1200,
                        900,
                        image::Rgba([245, 128, 32, 255]),
                    ))
                })
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while attachments.inline_images.is_pending(&source) {
            assert!(Instant::now() < deadline);
            attachments.poll_inline_images(&context);
            std::thread::sleep(Duration::from_millis(5));
        }

        let shown = row_height(&context, &mut attachments, &attachment, false);
        assert!(shown > 250.0, "Expected a tall preview, got {shown}");
        assert_eq!(
            row_height(&context, &mut attachments, &attachment, true),
            shown
        );
        attachments.inline_images.invalidate(|_| true);
        assert_eq!(
            row_height(&context, &mut attachments, &attachment, false),
            shown
        );
        attachments.invalidate_inline_image(&attachment.id);
        assert_eq!(
            row_height(&context, &mut attachments, &attachment, false),
            0.0
        );
    }

    #[test]
    fn archived_attachment_search_keeps_only_the_selected_page() {
        let directory = crate::storage::test_fixture_root().join(format!(
            "attachment-history-{}",
            crate::networking::room::random_id(),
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
