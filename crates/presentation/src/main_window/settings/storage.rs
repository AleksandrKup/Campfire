//! Inspect the portable data directory and remove a selected local download.

use super::super::{appearance, room_files::size};
use campfire_application::storage::{
    Copy as LocalCopy, CopyId, Error, Event, Inventory, Request, Workspace,
};
use iced::{
    Alignment, Element, Length, Theme,
    widget::{button, column, container, row, text, text_input, tooltip},
};
use std::borrow::Cow;

const MAX_VISIBLE_COPIES: usize = 50;

#[derive(Clone, Copy)]
pub struct StorageCopy {
    pub intro: &'static str,
    pub refresh: &'static str,
    pub working: &'static str,
    pub categories: [&'static str; 4],
    pub category: fn(&str, &str, u64) -> String,
    pub usage_hint: &'static str,
    pub skipped: fn(u64) -> String,
    pub copies: &'static str,
    pub copies_hint: &'static str,
    pub search: &'static str,
    pub empty: &'static str,
    pub match_limit: &'static str,
    pub delete: &'static str,
    pub delete_downloaded_confirm: &'static str,
    pub delete_partial_confirm: &'static str,
    pub delete_downloaded_note: &'static str,
    pub delete_partial_note: &'static str,
    pub cancel: &'static str,
    pub delete_copy: &'static str,
    pub removed: fn(&str) -> String,
    pub partial: fn(&str) -> String,
    pub error: fn(Error) -> &'static str,
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    Refresh,
    Search(String),
    Confirm(CopyId),
    Cancel,
    Remove,
}

#[derive(Default)]
pub(super) struct Panel {
    inventory: Option<Inventory>,
    operation: Option<Request>,
    confirmation: Option<CopyId>,
    query: String,
    matches: Vec<usize>,
    removed: Option<u64>,
    error: Option<Error>,
}

impl Panel {
    pub(super) fn open(&mut self, workspace: &mut dyn Workspace) {
        if self.inventory.is_none() && !self.is_busy() {
            self.submit(workspace, Request::Scan);
        }
    }

    pub(super) fn dismiss_confirmation(&mut self) {
        self.confirmation = None;
    }

    pub(super) fn is_busy(&self) -> bool {
        self.operation.is_some()
    }

    pub(super) fn is_removing(&self) -> bool {
        matches!(self.operation, Some(Request::Remove(_)))
    }

    pub(super) fn update(&mut self, workspace: &mut dyn Workspace, message: Message) {
        match message {
            Message::Refresh if !self.is_busy() && self.confirmation.is_none() => {
                self.removed = None;
                self.submit(workspace, Request::Scan);
            }
            Message::Search(value) => {
                self.query = value;
                self.filter_copies();
            }
            Message::Confirm(id) if !self.is_busy() && self.find_copy(id).is_some() => {
                self.confirmation = Some(id);
            }
            Message::Cancel => self.dismiss_confirmation(),
            Message::Remove if !self.is_busy() => {
                if let Some(id) = self.confirmation.take() {
                    self.removed = None;
                    self.submit(workspace, Request::Remove(id));
                }
            }
            _ => {}
        }
    }

    pub(super) fn poll(&mut self, workspace: &mut dyn Workspace) -> Option<String> {
        let result = workspace.poll()?;
        self.operation = None;
        match result {
            Event::Scanned(inventory) => {
                self.inventory = Some(inventory);
                self.filter_copies();
            }
            Event::Removed {
                attachment_id,
                bytes,
                partial,
            } => {
                self.removed = Some(bytes);
                self.inventory = None;
                self.matches.clear();
                self.submit(workspace, Request::Scan);
                return (!partial).then_some(attachment_id);
            }
            Event::Failed(error) => self.error = Some(error),
        }
        None
    }

    fn submit(&mut self, workspace: &mut dyn Workspace, request: Request) {
        self.error = None;
        match workspace.submit(request) {
            Ok(()) => self.operation = Some(request),
            Err(error) => self.error = Some(Error::Queue(error)),
        }
    }

    fn find_copy(&self, id: CopyId) -> Option<&LocalCopy> {
        self.inventory
            .as_ref()?
            .copies
            .get(id.position)
            .filter(|copy| copy.id == id)
    }

    fn filter_copies(&mut self) {
        self.matches.clear();
        if let Some(inventory) = &self.inventory {
            let query = self.query.trim().to_lowercase();
            self.matches.extend(
                inventory
                    .copies
                    .iter()
                    .enumerate()
                    .filter(|(_, copy)| {
                        query.is_empty()
                            || copy.file_name.to_lowercase().contains(&query)
                            || copy.attachment_id.contains(&query)
                    })
                    .take(MAX_VISIBLE_COPIES)
                    .map(|(index, _)| index),
            );
        }
    }

    pub(super) fn contents(&self, copy: StorageCopy) -> Element<'_, Message> {
        let enabled = !self.is_busy();
        let mut content = column![
            row![
                text(copy.intro).size(14).width(Length::Fill),
                button(copy.refresh)
                    .style(appearance::quiet)
                    .on_press_maybe(
                        (enabled && self.confirmation.is_none()).then_some(Message::Refresh)
                    ),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
        ]
        .spacing(10)
        .width(Length::Fill);
        if !enabled {
            content = content.push(text(copy.working).color(appearance::MUTED));
        }
        if let Some(bytes) = self.removed {
            content = content.push(text((copy.removed)(&size(bytes))).color(appearance::ONLINE));
        }
        if let Some(error) = self.error {
            content = content.push(text((copy.error)(error)).color(appearance::DANGER));
        }
        if let Some(file) = self.confirmation.and_then(|id| self.find_copy(id)) {
            return content.push(confirm(file, copy)).into();
        }
        let Some(inventory) = &self.inventory else {
            return content.into();
        };
        let mut totals = column![].spacing(5);
        for (name, category) in copy.categories.into_iter().zip(inventory.categories) {
            totals = totals.push(text((copy.category)(
                name,
                &size(category.bytes),
                category.files,
            )));
        }
        content = content
            .push(totals)
            .push(text(copy.usage_hint).size(13).color(appearance::MUTED));
        if inventory.incomplete || inventory.skipped != 0 {
            content = content.push(text((copy.skipped)(inventory.skipped)).style(
                |theme: &Theme| text::Style {
                    color: Some(theme.palette().primary),
                },
            ));
        }

        content = content
            .push(text(copy.copies).size(18))
            .push(text(copy.copies_hint).size(13).color(appearance::MUTED))
            .push(
                text_input(copy.search, &self.query)
                    .style(appearance::fields::text_input)
                    .on_input(Message::Search)
                    .padding(8),
            );
        if self.matches.is_empty() {
            content = content.push(text(copy.empty).color(appearance::MUTED));
        }
        for index in &self.matches {
            let file = &inventory.copies[*index];
            let name = tooltip(
                container(text(label(file, copy)).wrapping(iced::widget::text::Wrapping::None))
                    .width(Length::Fill)
                    .clip(true),
                text(&file.file_name),
                tooltip::Position::Top,
            );
            content = content.push(
                row![
                    name,
                    text(size(file.bytes)).color(appearance::MUTED),
                    button(copy.delete)
                        .style(appearance::danger)
                        .on_press_maybe(enabled.then_some(Message::Confirm(file.id))),
                ]
                .align_y(Alignment::Center)
                .spacing(12),
            );
        }
        if self.matches.len() == MAX_VISIBLE_COPIES {
            content = content.push(text(copy.match_limit).size(13).color(appearance::MUTED));
        }
        content.into()
    }
}

fn label(file: &LocalCopy, copy: StorageCopy) -> Cow<'_, str> {
    if file.partial {
        let id = file.attachment_id.get(..8).unwrap_or(&file.attachment_id);
        Cow::Owned((copy.partial)(id))
    } else {
        Cow::Borrowed(&file.file_name)
    }
}

fn confirm(file: &LocalCopy, copy: StorageCopy) -> Element<'_, Message> {
    let (title, note) = if file.partial {
        (copy.delete_partial_confirm, copy.delete_partial_note)
    } else {
        (copy.delete_downloaded_confirm, copy.delete_downloaded_note)
    };
    container(
        column![
            text(title).size(19),
            text(format!("{} · {}", label(file, copy), size(file.bytes)))
                .wrapping(text::Wrapping::WordOrGlyph),
            text(note).color(appearance::MUTED),
            row![
                button(copy.cancel)
                    .style(appearance::quiet)
                    .on_press(Message::Cancel),
                button(copy.delete_copy)
                    .style(appearance::danger)
                    .on_press(Message::Remove),
            ]
            .spacing(8)
            .width(Length::Fill)
            .wrap()
            .align_x(Alignment::End),
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(14)
    .style(|theme| appearance::card(theme, 10.0))
    .into()
}
