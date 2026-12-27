//! Search the local archive while the room workspace continues receiving events.

use super::{
    appearance,
    chat::{MediaCaption, display_text},
    chat_web, navigation,
};
use campfire_application::{
    chat::history_search::{
        ArchivedMessage, Direction, FileFilter, Filters, Found, HistorySearch, Page, Request,
        Scope, SearchError,
    },
    history::archive::ArchiveReadError,
};
use iced::{
    Alignment, Element, Font, Length, Task, font,
    widget::{Id, button, column, container, row, rule, scrollable, text, text_input},
};

const QUERY_ID: &str = "archive-search-query";

#[derive(Clone, Copy)]
pub(super) enum Placement {
    Beside(f32),
    Drawer(f32),
}

impl Placement {
    pub(super) fn for_workspace(width: f32) -> Self {
        if width >= 640.0 {
            Self::Beside((width * 0.4).clamp(300.0, 392.0))
        } else {
            Self::Drawer(width.min(340.0))
        }
    }
}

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
    pub date_placeholder: &'static str,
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
    ResetFilters,
    Submit,
    Newer,
    Older,
    Select(usize),
    Web(chat_web::Action),
    Back,
    Context,
    Jump(super::timeline::Jump),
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
            // The supplied room names are labels only. The worker searches
            // every local journal, including ones no longer in the sidebar.
            Scope::All(_) => true,
        });
        if affected {
            self.reset_results();
        }
    }

    pub(super) fn open(&mut self, scope: Scope) -> Task<Message> {
        let same_scope = match (&self.scope, &scope) {
            (Some(Scope::Room(previous)), Scope::Room(room)) => previous.id == room.id,
            (Some(Scope::All(_)), Scope::All(_)) => true,
            _ => false,
        };
        if !same_scope {
            self.reset_results();
            self.filters = Filters::default();
            self.show_filters = false;
        }
        self.scope = Some(scope);
        iced::widget::operation::focus(Id::new(QUERY_ID))
    }

    pub(super) fn close(&mut self) {
        if self.scope.take().is_some() {
            self.reset_results();
        }
    }

    pub(super) fn room_changed(&mut self, room_id: Option<&str>) {
        if let Some(Scope::Room(room)) = &self.scope
            && Some(room.id.as_str()) != room_id
        {
            self.close();
        }
    }

    pub(super) fn update(&mut self, message: Message) -> Task<Message> {
        let Some(scope) = &self.scope else {
            return Task::none();
        };
        match message {
            Message::Close => self.close(),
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
            Message::ResetFilters => {
                let query = std::mem::take(&mut self.filters.text);
                self.filters = Filters {
                    text: query,
                    ..Filters::default()
                };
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
        if !self.busy {
            return;
        }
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

    pub(super) fn pane(
        &self,
        copy: HistorySearchCopy,
        width: f32,
    ) -> Option<Element<'_, super::Message>> {
        let search = self.view(copy)?;
        Some(
            row![
                navigation::separator(),
                container(search.map(super::Message::HistorySearch))
                    .width(width)
                    .height(Length::Fill),
            ]
            .height(Length::Fill)
            .into(),
        )
    }

    fn view(&self, copy: HistorySearchCopy) -> Option<Element<'_, Message>> {
        let title = match self.scope.as_ref()? {
            Scope::Room(_) => copy.room,
            Scope::All(_) => copy.all_rooms,
        };
        let submit = (!self.busy && self.filters.is_active()).then_some(Message::Submit);
        let header = container(
            row![
                text(title)
                    .size(15)
                    .font(Font {
                        weight: font::Weight::Semibold,
                        ..Font::DEFAULT
                    })
                    .width(Length::Fill),
                appearance::icon_button(
                    appearance::Icon::Close,
                    appearance::MUTED,
                    copy.close,
                    Some(Message::Close),
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([0, 16])
        .center_y(navigation::HEADER_HEIGHT)
        .width(Length::Fill);
        let query = container(
            row![
                text_input(copy.query, &self.filters.text)
                    .style(appearance::fields::text_input)
                    .padding([8, 10])
                    .size(14)
                    .id(Id::new(QUERY_ID))
                    .on_input(Message::Query)
                    .on_submit_maybe(submit.clone()),
                appearance::icon_button(
                    appearance::Icon::Search,
                    appearance::TEXT,
                    copy.submit,
                    submit,
                ),
            ]
            .align_y(Alignment::Center)
            .spacing(4),
        )
        .padding([14, 16]);
        let filter_count = self.filters.active_filters();
        let filter_label = if filter_count == 0 {
            std::borrow::Cow::Borrowed(copy.filters)
        } else {
            std::borrow::Cow::Owned(format!("{} · {filter_count}", copy.filters))
        };
        let mut content = column![
            button(text(filter_label).size(13))
                .padding([6, 8])
                .style(if self.show_filters || filter_count != 0 {
                    appearance::selected_tab
                } else {
                    appearance::quiet
                })
                .on_press(Message::ToggleFilters)
        ]
        .spacing(12)
        .width(Length::Fill);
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
            content = content.push(text(label).size(14).color(appearance::DANGER));
        }
        if self.busy {
            content = content.push(text(copy.loading).size(14).color(appearance::MUTED));
        }
        if let Some(page) = &self.page {
            content = content.push(match &self.selection {
                Some(selection) => self.context_view(copy, page, selection),
                None => self.page_view(copy, page),
            });
        } else if !self.busy && self.error.is_none() {
            content = content.push(text(copy.hint).size(14).color(appearance::MUTED));
        }
        let view_key = (
            self.page.as_ref().map(|page| page.number),
            self.selection.as_ref().map(|selection| selection.index),
        );
        Some(
            container(column![
                header,
                rule::horizontal(1).style(appearance::rule_style),
                query,
                iced::widget::keyed_column([(
                    view_key,
                    scrollable(container(content).padding(iced::Padding::from([0, 16]).bottom(16)))
                        .style(appearance::fields::scrollable)
                        .spacing(6)
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into(),
                )])
                .height(Length::Fill),
            ])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(appearance::sidebar)
            .into(),
        )
    }

    fn filters_view(&self, copy: HistorySearchCopy) -> Element<'_, Message> {
        let file_buttons = [
            (FileFilter::All, copy.all_messages),
            (FileFilter::WithFiles, copy.with_files),
            (FileFilter::WithoutFiles, copy.without_files),
        ]
        .into_iter()
        .fold(row![].spacing(6), |buttons, (filter, label)| {
            buttons.push(
                button(text(label).size(13))
                    .padding([6, 8])
                    .style(if filter == self.filters.files {
                        appearance::selected
                    } else {
                        appearance::quiet
                    })
                    .on_press_maybe(
                        (filter != self.filters.files).then_some(Message::Files(filter)),
                    ),
            )
        });
        column![
            text_input(copy.author, &self.filters.author)
                .style(appearance::fields::text_input)
                .on_input(Message::Author),
            row![
                column![
                    text(copy.from).size(13).color(appearance::MUTED),
                    text_input(copy.date_placeholder, &self.filters.after)
                        .style(appearance::fields::text_input)
                        .size(14)
                        .on_input(Message::After),
                ]
                .spacing(4),
                column![
                    text(copy.to).size(13).color(appearance::MUTED),
                    text_input(copy.date_placeholder, &self.filters.before)
                        .style(appearance::fields::text_input)
                        .size(14)
                        .on_input(Message::Before),
                ]
                .spacing(4),
            ]
            .spacing(8),
            file_buttons.wrap(),
            button(text(crate::localization::tr!(search_reset_filters)).size(13))
                .style(appearance::quiet)
                .on_press_maybe(
                    (self.filters.active_filters() != 0).then_some(Message::ResetFilters)
                ),
        ]
        .spacing(8)
        .into()
    }

    fn page_view<'a>(&self, copy: HistorySearchCopy, page: &'a Page) -> Element<'a, Message> {
        let mut content =
            column![text((copy.results)(page.total, page.number)).size(14)].spacing(8);
        if page.skipped_lines != 0 || page.unavailable_files != 0 {
            content = content.push(
                text((copy.skipped)(page.skipped_lines, page.unavailable_files))
                    .size(13)
                    .color(appearance::MUTED),
            );
        }
        if page.matches.is_empty() {
            return content
                .push(text(copy.no_results).size(14).color(appearance::MUTED))
                .into();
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
                    let mut summary = column![
                        text(&hit.message.author).size(13),
                        text(super::chat::archive_timestamp(hit.message.timestamp))
                            .size(12)
                            .color(appearance::MUTED),
                    ];
                    if matches!(self.scope, Some(Scope::All(_))) {
                        summary = summary.push(
                            text(room_label(&hit.room_name, copy.saved_room))
                                .size(12)
                                .color(appearance::MUTED),
                        );
                    }
                    rows.push(
                        row![
                            button(summary.push(text(snippet).size(14)).spacing(4))
                                .padding([9, 10])
                                .style(appearance::quiet)
                                .width(Length::Fill)
                                .on_press_maybe((!self.busy).then_some(Message::Select(index))),
                            appearance::icon_button(
                                appearance::Icon::ArrowRight,
                                appearance::MUTED,
                                crate::localization::tr!(timeline_jump),
                                (!self.busy).then(|| Message::Jump(super::timeline::Jump {
                                    room: hit.room_id.clone(),
                                    channel: hit.channel,
                                    target: hit.target.clone(),
                                })),
                            ),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                });
        content
            .push(matches)
            .push(
                row![
                    button(text(copy.newer).size(13))
                        .style(appearance::quiet)
                        .on_press_maybe((!self.busy && page.number > 1).then_some(Message::Newer)),
                    button(text(copy.older).size(13))
                        .style(appearance::quiet)
                        .on_press_maybe((!self.busy && page.has_older).then_some(Message::Older)),
                ]
                .spacing(8)
                .wrap(),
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
                text(&message.author).size(14),
                text(super::chat::archive_timestamp(message.timestamp))
                    .size(12)
                    .color(appearance::MUTED),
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
            text(room_label(&hit.room_name, copy.saved_room)).size(15),
            row![
                button(text(copy.back).size(13))
                    .style(appearance::quiet)
                    .on_press_maybe((!self.busy).then_some(Message::Back)),
                button(text(copy.context).size(13))
                    .style(appearance::quiet)
                    .on_press_maybe(
                        (!self.busy && selected.context.is_none()).then_some(Message::Context)
                    ),
                button(text(crate::localization::tr!(timeline_jump)).size(13))
                    .style(appearance::quiet)
                    .on_press_maybe((!self.busy).then(|| Message::Jump(super::timeline::Jump {
                        room: hit.room_id.clone(),
                        channel: hit.channel,
                        target: hit.target.clone(),
                    }))),
            ]
            .spacing(8)
            .wrap(),
            context,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    struct Search {
        cancellations: Rc<Cell<usize>>,
    }
    impl HistorySearch for Search {
        fn start(&mut self, _: Request) -> Result<(), SearchError> {
            Ok(())
        }
        fn page(&mut self, _: Direction) -> Result<(), SearchError> {
            Ok(())
        }
        fn context(&mut self, _: usize) -> Result<(), SearchError> {
            Ok(())
        }
        fn poll(&mut self) -> Option<Result<Found, SearchError>> {
            None
        }
        fn cancel(&mut self) {
            self.cancellations.set(self.cancellations.get() + 1);
        }
    }

    #[test]
    fn archive_revision_clears_the_open_result_and_context_but_keeps_filters() {
        let cancellations = Rc::new(Cell::new(0));
        let mut panel = Panel::new(Box::new(Search {
            cancellations: cancellations.clone(),
        }));
        let _ = panel.open(Scope::All(Vec::new()));
        panel.filters.text = "before".into();
        panel.filters.author = "Author".into();
        panel.busy = true;
        panel.page = Some(Page {
            matches: Vec::new(),
            number: 1,
            total: 1,
            has_older: false,
            skipped_lines: 0,
            unavailable_files: 0,
        });
        panel.selection = Some(Selection {
            index: 0,
            body: chat_web::Formatted::parse("before"),
            context: Some(Vec::new()),
        });
        let before = cancellations.get();
        panel.archive_changed("not-in-the-sidebar");
        assert_eq!(cancellations.get(), before + 1);
        assert!(panel.selection.is_none() && panel.page.is_none() && !panel.is_busy());
        assert_eq!(panel.filters.text, "before");
        assert_eq!(panel.filters.author, "Author");

        let _ = panel.open(Scope::Room(
            campfire_application::chat::history_search::SearchRoom {
                id: "this-room".into(),
                name: "Room".into(),
            },
        ));
        panel.busy = true;
        panel.archive_changed("other-room");
        assert!(panel.is_busy());
        panel.archive_changed("this-room");
        assert!(!panel.is_busy());
    }

    #[test]
    fn reset_filters_keeps_query_and_invalidates_the_old_results_and_worker() {
        let cancellations = Rc::new(Cell::new(0));
        let mut panel = Panel::new(Box::new(Search {
            cancellations: cancellations.clone(),
        }));
        let _ = panel.open(Scope::All(Vec::new()));
        panel.filters = Filters {
            text: "искомое сообщение".into(),
            author: "Друг".into(),
            after: "2026-01-01".into(),
            before: "2026-02-01".into(),
            files: FileFilter::WithFiles,
        };
        panel.busy = true;
        panel.error = Some(SearchError::InvalidRange);
        let before = cancellations.get();
        let _ = panel.update(Message::ResetFilters);
        assert_eq!(panel.filters.text, "искомое сообщение");
        assert_eq!(panel.filters.active_filters(), 0);
        assert_eq!(cancellations.get(), before + 1);
        assert!(!panel.busy);
        assert!(panel.error.is_none());
    }
}
