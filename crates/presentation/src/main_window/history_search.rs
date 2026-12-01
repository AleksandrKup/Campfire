//! Search the local archive while the room workspace continues receiving events.

use super::{
    chat::{MediaCaption, display_text},
    chat_web,
};
use campfire_application::{
    chat::history_search::{
        ArchivedMessage, Direction, FileFilter, Filters, Found, HistorySearch, Page, Request,
        Scope, SearchError,
    },
    history::archive::ArchiveReadError,
};
use iced::{
    Element, Length, Subscription, Task,
    keyboard::{Event, Key, key::Named},
    widget::{Id, button, column, container, row, scrollable, space, text, text_input},
};

const QUERY_ID: &str = "archive-search-query";

#[derive(Clone, Copy)]
pub struct HistorySearchCopy {
    pub room: &'static str,
    pub all_rooms: &'static str,
    pub close: &'static str,
    pub query: &'static str,
    pub submit: &'static str,
    pub filters: &'static str,
    pub author: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    pub all_messages: &'static str,
    pub with_files: &'static str,
    pub without_files: &'static str,
    pub hint: &'static str,
    pub loading: &'static str,
    pub no_results: &'static str,
    pub newer: &'static str,
    pub older: &'static str,
    pub saved_room: &'static str,
    pub back: &'static str,
    pub context: &'static str,
    pub message: &'static str,
    pub invalid_date: &'static str,
    pub invalid_range: &'static str,
    pub start_failed: &'static str,
    pub interrupted: &'static str,
    pub archive_error: fn(ArchiveReadError) -> &'static str,
    pub media_caption: MediaCaption,
    pub results: fn(u64, usize) -> String,
    pub skipped: fn(u64, u64) -> String,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Close,
    Query(String),
    ToggleFilters,
    Author(String),
    After(String),
    Before(String),
    Files(FileFilter),
    Submit,
    Newer,
    Older,
    Select(usize),
    Web(chat_web::Action),
    Back,
    Context,
}

struct Selection {
    index: usize,
    body: chat_web::Formatted,
    context: Option<Vec<(ArchivedMessage, chat_web::Formatted)>>,
}

pub(super) struct Panel {
    port: Box<dyn HistorySearch>,
    scope: Option<Scope>,
    filters: Filters,
    show_filters: bool,
    busy: bool,
    page: Option<Page>,
    selection: Option<Selection>,
    error: Option<SearchError>,
}

impl Panel {
    pub(super) fn new(port: Box<dyn HistorySearch>) -> Self {
        Self {
            port,
            scope: None,
            filters: Filters::default(),
            show_filters: false,
            busy: false,
            page: None,
            selection: None,
            error: None,
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.scope.is_some()
    }

    pub(super) fn is_busy(&self) -> bool {
        self.busy
    }

    pub(super) fn archive_changed(&mut self, room_id: &str) {
        let affected = self.scope.as_ref().is_some_and(|scope| match scope {
            Scope::Room(room) => room.id == room_id,
            Scope::All(rooms) => rooms.iter().any(|room| room.id == room_id),
        });
        if affected {
            self.reset_results();
        }
    }

    pub(super) fn open(&mut self, scope: Scope) -> Task<Message> {
        self.reset_results();
        self.scope = Some(scope);
        self.filters = Filters::default();
        iced::widget::operation::focus(Id::new(QUERY_ID))
    }

    pub(super) fn update(&mut self, message: Message) -> Task<Message> {
        let Some(scope) = &self.scope else {
            return Task::none();
        };
        match message {
            Message::Close => {
                self.reset_results();
                self.scope = None;
            }
            Message::ToggleFilters => self.show_filters = !self.show_filters,
            Message::Query(value) => {
                self.filters.text = limit_input(value, 256);
                self.reset_results();
            }
            Message::Author(value) => {
                self.filters.author = limit_input(value, 128);
                self.reset_results();
            }
            Message::After(value) => {
                self.filters.after = limit_input(value, 10);
                self.reset_results();
            }
            Message::Before(value) => {
                self.filters.before = limit_input(value, 10);
                self.reset_results();
            }
            Message::Files(filter) => {
                self.filters.files = filter;
                self.reset_results();
            }
            Message::Submit if !self.busy && self.filters.is_active() => {
                let request = Request {
                    scope: scope.clone(),
                    filters: self.filters.clone(),
                };
                self.reset_results();
                let result = self.port.start(request);
                self.started(result);
            }
            Message::Newer | Message::Older if !self.busy && self.selection.is_none() => {
                let direction = if matches!(message, Message::Newer) {
                    Direction::Newer
                } else {
                    Direction::Older
                };
                let result = self.port.page(direction);
                self.started(result);
            }
            Message::Select(index) if !self.busy => {
                if let Some(hit) = self.page.as_ref().and_then(|page| page.matches.get(index)) {
                    self.selection = Some(Selection {
                        index,
                        body: chat_web::Formatted::parse(&hit.message.text),
                        context: None,
                    });
                    self.error = None;
                }
            }
            Message::Back if !self.busy => self.selection = None,
            Message::Context if !self.busy => {
                if let Some(selection) = &self.selection {
                    let result = self.port.context(selection.index);
                    self.started(result);
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn reset_results(&mut self) {
        self.port.cancel();
        self.busy = false;
        self.error = None;
        self.page = None;
        self.selection = None;
    }

    fn started(&mut self, result: Result<(), SearchError>) {
        self.busy = result.is_ok();
        self.error = result.err();
    }

    pub(super) fn poll(&mut self) {
        let Some(result) = self.port.poll() else {
            return;
        };
        self.busy = false;
        match result {
            Ok(Found::Page(page)) => self.page = Some(page),
            Ok(Found::Context(context)) => {
                if let Some(selection) = &mut self.selection {
                    selection.context = Some(
                        context
                            .into_iter()
                            .map(|message| {
                                let body = chat_web::Formatted::parse(&message.text);
                                (message, body)
                            })
                            .collect(),
                    );
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn view(&self, copy: HistorySearchCopy) -> Option<Element<'_, Message>> {
        let title = match self.scope.as_ref()? {
            Scope::Room(_) => copy.room,
            Scope::All(_) => copy.all_rooms,
        };
        let can_search = !self.busy && self.filters.is_active();
        let submit = can_search.then_some(Message::Submit);
        let mut content = column![
            row![
                text(title).size(24),
                space::horizontal(),
                button(copy.close).on_press(Message::Close)
            ]
            .align_y(iced::Alignment::Center),
            row![
                text_input(copy.query, &self.filters.text)
                    .id(Id::new(QUERY_ID))
                    .on_input(Message::Query)
                    .on_submit_maybe(submit.clone()),
                button(copy.filters).on_press(Message::ToggleFilters),
                button(copy.submit).on_press_maybe(submit),
            ]
            .spacing(8),
        ]
        .spacing(12);
        if self.show_filters {
            content = content.push(self.filters_view(copy));
        }
        if let Some(error) = self.error {
            let label = match error {
                SearchError::InvalidDate => copy.invalid_date,
                SearchError::InvalidRange => copy.invalid_range,
                SearchError::CouldNotStart => copy.start_failed,
                SearchError::Interrupted => copy.interrupted,
                SearchError::Archive(error) => (copy.archive_error)(error),
            };
            content = content.push(text(label));
        }
        if self.busy {
            content = content.push(text(copy.loading));
        }
        if let Some(page) = &self.page {
            content = content.push(match &self.selection {
                Some(selection) => self.context_view(copy, page, selection),
                None => self.page_view(copy, page),
            });
        } else if !self.busy && self.error.is_none() {
            content = content.push(text(copy.hint));
        }
        Some(container(content.width(Length::Fill)).padding(24).into())
    }

    fn filters_view(&self, copy: HistorySearchCopy) -> Element<'_, Message> {
        let file_buttons = [
            (FileFilter::All, copy.all_messages),
            (FileFilter::WithFiles, copy.with_files),
            (FileFilter::WithoutFiles, copy.without_files),
        ]
        .into_iter()
        .fold(row![].spacing(8), |buttons, (filter, label)| {
            buttons.push(
                button(label)
                    .style(if filter == self.filters.files {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press_maybe(
                        (filter != self.filters.files).then_some(Message::Files(filter)),
                    ),
            )
        });
        column![
            text_input(copy.author, &self.filters.author).on_input(Message::Author),
            row![
                text(copy.from),
                text_input("YYYY-MM-DD", &self.filters.after)
                    .on_input(Message::After)
                    .width(150),
                text(copy.to),
                text_input("YYYY-MM-DD", &self.filters.before)
                    .on_input(Message::Before)
                    .width(150),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
            file_buttons,
        ]
        .spacing(8)
        .into()
    }

    fn page_view<'a>(&self, copy: HistorySearchCopy, page: &'a Page) -> Element<'a, Message> {
        let mut content = column![text((copy.results)(page.total, page.number))].spacing(8);
        if page.skipped_lines != 0 || page.unavailable_files != 0 {
            content = content.push(text((copy.skipped)(
                page.skipped_lines,
                page.unavailable_files,
            )));
        }
        if page.matches.is_empty() {
            return content.push(text(copy.no_results)).into();
        }
        let matches =
            page.matches
                .iter()
                .enumerate()
                .fold(column![].spacing(6), |rows, (index, hit)| {
                    let snippet =
                        display_text(&hit.snippet, hit.message.media.as_ref(), copy.media_caption);
                    let snippet = if snippet.is_empty() {
                        std::borrow::Cow::Borrowed(copy.message)
                    } else {
                        snippet
                    };
                    rows.push(
                        button(
                            column![
                                text(format!(
                                    "{} · {}",
                                    room_label(&hit.room_name, copy.saved_room),
                                    hit.message.author
                                )),
                                text(snippet),
                            ]
                            .spacing(4),
                        )
                        .width(Length::Fill)
                        .on_press_maybe((!self.busy).then_some(Message::Select(index))),
                    )
                });
        content
            .push(scrollable(matches).height(Length::Fill))
            .push(
                row![
                    button(copy.newer)
                        .on_press_maybe((!self.busy && page.number > 1).then_some(Message::Newer)),
                    button(copy.older)
                        .on_press_maybe((!self.busy && page.has_older).then_some(Message::Older)),
                ]
                .spacing(8),
            )
            .into()
    }

    fn context_view<'a>(
        &self,
        copy: HistorySearchCopy,
        page: &'a Page,
        selected: &'a Selection,
    ) -> Element<'a, Message> {
        let hit = &page.matches[selected.index];
        let message_view = |message: &'a ArchivedMessage, formatted: &'a chat_web::Formatted| {
            let mut body = column![
                text(&message.author).size(17),
                formatted
                    .text_view(display_text(
                        &message.text,
                        message.media.as_ref(),
                        copy.media_caption
                    ))
                    .map(Message::Web),
            ]
            .spacing(4);
            if !message.attachments.is_empty() {
                body = body.push(text(&message.attachments));
            }
            if let Some(media) = &message.media {
                body = body.push(text(media.name.as_str()));
            }
            body
        };
        let context = match &selected.context {
            Some(messages) => messages
                .iter()
                .fold(column![].spacing(16), |rows, (message, formatted)| {
                    rows.push(message_view(message, formatted))
                }),
            None => column![message_view(&hit.message, &selected.body)],
        };
        column![
            text(room_label(&hit.room_name, copy.saved_room)).size(20),
            row![
                button(copy.back).on_press_maybe((!self.busy).then_some(Message::Back)),
                button(copy.context).on_press_maybe(
                    (!self.busy && selected.context.is_none()).then_some(Message::Context)
                ),
            ]
            .spacing(8),
            scrollable(context).height(Length::Fill),
        ]
        .spacing(8)
        .into()
    }
}

fn room_label<'a>(name: &'a str, fallback: &'static str) -> &'a str {
    if name.is_empty() { fallback } else { name }
}

fn limit_input(mut value: String, characters: usize) -> String {
    if let Some((index, _)) = value.char_indices().nth(characters) {
        value.truncate(index);
    }
    value
}

pub(super) fn shortcuts() -> Subscription<Message> {
    iced::event::listen_with(|event, _, _| match event {
        iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Named(Named::Escape),
            repeat: false,
            ..
        }) => Some(Message::Close),
        _ => None,
    })
}
