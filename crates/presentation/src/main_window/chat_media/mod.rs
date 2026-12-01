//! Room composer picker, its selected draft and the on-demand timeline images.

mod pictures;

use super::appearance::{self, Icon};
use super::chat_mentions::COMPOSER_ID;
use crate::localization::tr;
use campfire_application::{
    chat::{
        MediaKind,
        media::{ChatMedia, Error, Library, MAX_NAME_CHARACTERS, PackEntry, PackPreview},
    },
    session::SessionId,
};
use iced::{
    Alignment, ContentFit, Element, Length, Task,
    widget::{
        button, column, container, image, pick_list, row, scrollable, space, text, text_input,
        tooltip,
    },
};
use std::{fmt, sync::Arc};

const PAGE_SIZE: usize = 16;
const UNICODE: [&str; 12] = [
    "😀", "😂", "😍", "😎", "😮", "😢", "❤", "👍", "🔥", "🎉", "👋", "✨",
];

fn caption(media: &ChatMedia) -> String {
    let label = match media.kind() {
        MediaKind::Emoji => tr!(emoji),
        MediaKind::Sticker => tr!(sticker),
    };
    tr!(iced_chat_media_caption, label, media.name())
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Toggle,
    Close,
    Switch(MediaKind),
    Search(String),
    Filter(Filter),
    Page(usize),
    Choose(SessionId, usize),
    Insert(&'static str),
    Remove,
    Refresh,
    OpenDirectory,
    Entries(SessionId, Result<Vec<PackEntry>, Error>),
    Previews(SessionId, Vec<Preview>),
    DirectoryOpened(SessionId, Result<(), Error>),
    Image(pictures::Message),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Filter {
    All,
    Pack(Option<String>),
}

impl fmt::Display for Filter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::All => tr!(all_packs),
            Self::Pack(None) => tr!(no_pack),
            Self::Pack(Some(name)) => match name.as_str() {
                "Костёр" => tr!(chat_pack_campfire),
                "Лесные друзья" => tr!(chat_pack_forest_friends),
                "Игровой вечер" => tr!(chat_pack_game_night),
                "Связь у костра" => tr!(chat_pack_around_the_campfire),
                "Зверские эмоции" => tr!(chat_pack_wild_emotions),
                _ => name,
            },
        })
    }
}

#[derive(Clone)]
pub(super) struct Preview {
    media: Arc<ChatMedia>,
    image: image::Handle,
}

impl fmt::Debug for Preview {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Preview")
            .field("name", &self.media.name())
            .finish_non_exhaustive()
    }
}

impl From<PackPreview> for Preview {
    fn from(preview: PackPreview) -> Self {
        let pixels = preview.thumbnail;
        Self {
            media: preview.media,
            image: image::Handle::from_rgba(pixels.width, pixels.height, pixels.rgba),
        }
    }
}

struct Picker {
    kind: MediaKind,
    catalog: SessionId,
    entries: Option<Vec<PackEntry>>,
    filters: Vec<Filter>,
    filter: Filter,
    query: String,
    matches: Vec<usize>,
    page: usize,
    page_ticket: SessionId,
    previews: Option<Vec<Preview>>,
    error: Option<Error>,
}

impl Picker {
    fn new(kind: MediaKind) -> Self {
        Self {
            kind,
            catalog: SessionId::unique(),
            entries: None,
            filters: vec![Filter::All],
            filter: Filter::All,
            query: String::new(),
            matches: Vec::new(),
            page: 0,
            page_ticket: SessionId::unique(),
            previews: None,
            error: None,
        }
    }

    fn load(&mut self, entries: Vec<PackEntry>) {
        for entry in &entries {
            let filter = Filter::Pack(entry.pack.clone());
            if self.filters.last() != Some(&filter) {
                self.filters.push(filter);
            }
        }
        self.entries = Some(entries);
        self.filter();
    }

    fn filter(&mut self) {
        let query = self.query.trim().to_lowercase();
        self.matches.clear();
        if let Some(entries) = &self.entries {
            self.matches
                .extend(entries.iter().enumerate().filter_map(|(index, entry)| {
                    let matches_pack = match &self.filter {
                        Filter::All => true,
                        Filter::Pack(pack) => &entry.pack == pack,
                    };
                    (matches_pack
                        && (query.is_empty() || entry.name.to_lowercase().contains(&query)))
                    .then_some(index)
                }));
        }
        self.set_page(0);
    }

    fn set_page(&mut self, page: usize) {
        self.page = page;
        self.page_ticket = SessionId::unique();
        self.previews = None;
    }

    fn pages(&self) -> usize {
        self.matches.len().div_ceil(PAGE_SIZE)
    }

    fn view(&self, enabled: bool) -> Element<'_, Message> {
        let tabs = row![
            tab(tr!(emoji), self.kind, MediaKind::Emoji, enabled),
            tab(tr!(stickers), self.kind, MediaKind::Sticker, enabled),
            space::horizontal(),
            appearance::icon_button(
                Icon::Close,
                appearance::MUTED,
                tr!(close),
                Some(Message::Close)
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let packs = row![
            pick_list(&self.filters[..], Some(&self.filter), Message::Filter)
                .style(appearance::fields::pick_list)
                .menu_style(appearance::fields::pick_menu)
                .width(175),
            text_input(tr!(search_by_name), &self.query)
                .on_input(Message::Search)
                .style(appearance::fields::text_input)
                .width(Length::Fill),
        ]
        .spacing(8);
        let mut content = column![tabs].spacing(9);
        if self.kind == MediaKind::Emoji {
            let unicode = row(UNICODE.into_iter().map(|emoji| {
                button(container(text(emoji).size(20)).center(32))
                    .padding(0)
                    .style(appearance::link)
                    .on_press_maybe(enabled.then_some(Message::Insert(emoji)))
                    .into()
            }))
            .spacing(3)
            .wrap();
            content = content.push(unicode);
        }
        content = content.push(packs);
        let grid: Element<'_, Message> = match &self.previews {
            Some(previews) if previews.is_empty() => text(tr!(no_matches))
                .size(14)
                .color(appearance::MUTED)
                .into(),
            Some(previews) => row(previews.iter().enumerate().map(|(index, preview)| {
                tooltip(
                    button(
                        image(preview.image.clone())
                            .width(48)
                            .height(48)
                            .content_fit(ContentFit::Contain),
                    )
                    .padding(4)
                    .style(appearance::link)
                    .on_press_maybe(enabled.then_some(Message::Choose(self.page_ticket, index))),
                    text(preview.media.name()).size(13),
                    tooltip::Position::Top,
                )
                .style(|theme| appearance::card(theme, 8.0))
                .into()
            }))
            .spacing(4)
            .wrap()
            .into(),
            None if self.error.is_some() => space().into(),
            None => text(tr!(iced_loading_chat_media))
                .size(14)
                .color(appearance::MUTED)
                .into(),
        };
        content = content.push(
            container(
                scrollable(grid)
                    .style(appearance::fields::scrollable)
                    .spacing(4),
            )
            .max_height(170),
        );
        if self.pages() > 1 {
            content = content.push(
                row![
                    button("‹")
                        .style(appearance::quiet)
                        .on_press_maybe((self.page > 0).then(|| Message::Page(self.page - 1))),
                    text(format!("{} / {}", self.page + 1, self.pages()))
                        .size(13)
                        .color(appearance::MUTED),
                    button("›").style(appearance::quiet).on_press_maybe(
                        (self.page + 1 < self.pages()).then(|| Message::Page(self.page + 1))
                    ),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            );
        }
        if let Some(error) = self.error {
            content = content.push(
                text(match error {
                    Error::Catalog => tr!(iced_chat_media_catalog_failed),
                    Error::Directory => tr!(iced_chat_media_directory_failed),
                })
                .size(13)
                .color(appearance::DANGER),
            );
        }
        container(
            content.push(
                row![
                    button(text(tr!(refresh_packs)).size(13))
                        .style(appearance::link)
                        .on_press(Message::Refresh),
                    button(text(tr!(open_packs_folder)).size(13))
                        .style(appearance::link)
                        .on_press(Message::OpenDirectory),
                ]
                .spacing(4)
                .wrap(),
            ),
        )
        .width(Length::Fill)
        .max_width(405)
        .padding(12)
        .style(appearance::dialog)
        .into()
    }
}

fn tab(
    label: &'static str,
    current: MediaKind,
    kind: MediaKind,
    enabled: bool,
) -> Element<'static, Message> {
    button(text(label).size(14))
        .padding([7, 10])
        .style(if current == kind {
            appearance::selected_tab
        } else {
            appearance::link
        })
        .on_press_maybe((enabled && current != kind).then_some(Message::Switch(kind)))
        .into()
}

#[derive(Default)]
pub(super) struct Panel {
    picker: Option<Picker>,
    selected: Option<Preview>,
    reading: Option<SessionId>,
    directory_pending: bool,
    pictures: pictures::Images,
}

impl Panel {
    pub(super) fn selected(&self) -> Option<Arc<ChatMedia>> {
        self.selected.as_ref().map(|preview| preview.media.clone())
    }

    pub(super) fn has_selection(&self) -> bool {
        self.selected.is_some()
    }

    pub(super) fn close(&mut self) -> bool {
        self.picker.take().is_some()
    }

    pub(super) fn is_open(&self) -> bool {
        self.picker.is_some()
    }

    pub(super) fn clear_selection(&mut self) {
        self.close();
        self.selected = None;
    }

    pub(super) fn reset(&mut self) {
        self.clear_selection();
        self.pictures.reset();
    }

    pub(super) fn picker(&self, enabled: bool) -> Option<Element<'_, Message>> {
        self.picker.as_ref().map(|picker| picker.view(enabled))
    }

    pub(super) fn selection(&self, enabled: bool) -> Option<Element<'_, Message>> {
        let selected = self.selected.as_ref()?;
        Some(
            container(
                row![
                    image(selected.image.clone())
                        .width(34)
                        .height(34)
                        .content_fit(ContentFit::Contain),
                    text(caption(&selected.media)).size(14),
                    appearance::icon_button(
                        Icon::Close,
                        appearance::MUTED,
                        tr!(remove),
                        enabled.then_some(Message::Remove)
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([4, 8])
            .style(|theme| appearance::card(theme, 8.0))
            .into(),
        )
    }

    pub(super) fn inline<'a>(
        &'a self,
        session: SessionId,
        media: &'a Arc<ChatMedia>,
    ) -> Element<'a, Message> {
        self.pictures.view(session, media).map(Message::Image)
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        backend: &dyn Library,
        session: Option<SessionId>,
        editable: bool,
    ) -> (Task<Message>, Option<&'static str>) {
        match message {
            Message::Image(message) => {
                return (
                    self.pictures
                        .update(message, session, backend)
                        .map(Message::Image),
                    None,
                );
            }
            Message::Entries(ticket, result) if self.reading == Some(ticket) => {
                self.reading = None;
                if let Some(picker) = self
                    .picker
                    .as_mut()
                    .filter(|picker| picker.catalog == ticket)
                {
                    match result {
                        Ok(entries) => picker.load(entries),
                        Err(error) => {
                            picker.error = Some(error);
                            picker.load(Vec::new());
                        }
                    }
                }
            }
            Message::Previews(ticket, previews) if self.reading == Some(ticket) => {
                self.reading = None;
                if let Some(picker) = self
                    .picker
                    .as_mut()
                    .filter(|picker| picker.page_ticket == ticket)
                {
                    picker.previews = Some(previews);
                }
            }
            Message::DirectoryOpened(ticket, result) => {
                self.directory_pending = false;
                if let Some(picker) = self
                    .picker
                    .as_mut()
                    .filter(|picker| picker.catalog == ticket)
                    && let Err(error) = result
                {
                    picker.error = Some(error);
                }
            }
            Message::Toggle if editable => {
                if !self.close() {
                    self.picker = Some(Picker::new(MediaKind::Emoji));
                }
            }
            Message::Close => {
                self.close();
            }
            Message::Remove if editable => self.selected = None,
            message if editable => {
                if let Some(picker) = &mut self.picker {
                    match message {
                        Message::Switch(kind) => self.picker = Some(Picker::new(kind)),
                        Message::Refresh => self.picker = Some(Picker::new(picker.kind)),
                        Message::Search(query) => {
                            picker.query = if let Some((end, _)) =
                                query.char_indices().nth(MAX_NAME_CHARACTERS)
                            {
                                query[..end].into()
                            } else {
                                query
                            };
                            picker.filter();
                        }
                        Message::Filter(filter) => {
                            picker.filter = filter;
                            picker.filter();
                        }
                        Message::Page(page) if page < picker.pages() => picker.set_page(page),
                        Message::Choose(ticket, index) if ticket == picker.page_ticket => {
                            if let Some(preview) =
                                picker.previews.as_ref().and_then(|prev| prev.get(index))
                            {
                                self.selected = Some(preview.clone());
                                self.close();
                                return (focus_composer(), None);
                            }
                        }
                        Message::Insert(emoji) => {
                            self.close();
                            return (focus_composer(), Some(emoji));
                        }
                        Message::OpenDirectory if !self.directory_pending => {
                            self.directory_pending = true;
                            let ticket = picker.catalog;
                            return (
                                Task::perform(
                                    backend.open_pack_directory(picker.kind),
                                    move |result| Message::DirectoryOpened(ticket, result),
                                ),
                                None,
                            );
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        (self.schedule(backend), None)
    }

    fn schedule(&mut self, backend: &dyn Library) -> Task<Message> {
        if self.reading.is_some() {
            return Task::none();
        }
        let Some(picker) = &mut self.picker else {
            return Task::none();
        };
        let Some(entries) = &picker.entries else {
            let ticket = picker.catalog;
            self.reading = Some(ticket);
            return Task::perform(backend.entries(picker.kind), move |result| {
                Message::Entries(ticket, result)
            });
        };
        if picker.previews.is_some() {
            return Task::none();
        }
        if picker.matches.is_empty() {
            picker.previews = Some(Vec::new());
            return Task::none();
        }
        let page = picker
            .matches
            .iter()
            .skip(picker.page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .map(|&index| entries[index].clone())
            .collect();
        let ticket = picker.page_ticket;
        self.reading = Some(ticket);
        Task::perform(backend.previews(picker.kind, page), move |previews| {
            Message::Previews(ticket, previews.into_iter().map(Into::into).collect())
        })
    }
}

fn focus_composer() -> Task<Message> {
    iced::widget::operation::focus(iced::widget::Id::new(COMPOSER_ID))
}
