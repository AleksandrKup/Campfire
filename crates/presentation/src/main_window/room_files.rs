//! Iced state for confirming attachment sends and browsing room files.

mod images;
use super::appearance;
use campfire_application::{
    chat::{
        room_actions::MessageTarget,
        room_files::{
            Destination, FileAction, FileError, FileEvent, FileInfo, FileOperation, FilePage,
            FileRequest, FileStatus, FileTarget, FileUpdate, MAX_ATTACHMENTS,
        },
    },
    room::RoomMessage,
    session::SessionId,
};
use iced::{
    Alignment, Element, Length, Subscription,
    widget::{button, column, container, row, scrollable, space, text, text_editor, text_input},
};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

#[derive(Clone, Copy)]
pub struct RoomFilesCopy {
    pub attach: &'static str,
    pub title: &'static str,
    pub room_files: &'static str,
    pub close: &'static str,
    pub cancel: &'static str,
    pub send: &'static str,
    pub remove: &'static str,
    pub clipboard_image: &'static str,
    pub caption: &'static str,
    pub query: &'static str,
    pub find: &'static str,
    pub previous: &'static str,
    pub next: &'static str,
    pub no_files: &'static str,
    pub loading: &'static str,
    pub download: &'static str,
    pub retry: &'static str,
    pub reveal: &'static str,
    pub verify: &'static str,
    pub downloaded: &'static str,
    pub verified: &'static str,
    pub queued: &'static str,
    pub saving: &'static str,
    pub cancelled: &'static str,
    pub error: fn(&FileError) -> String,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Image(images::Action),
    Pick,
    PasteImage,
    Dropped(PathBuf),
    Remove(usize),
    Caption(text_editor::Action),
    Send,
    List,
    Query(String),
    Find,
    Previous,
    Next,
    File(FileTarget, FileOperation),
    Close,
}

#[derive(Default)]
pub(super) struct State {
    images: images::Images,
    destination: Option<Destination>,
    view_id: Option<SessionId>,
    picker: Option<SessionId>,
    sending: Option<SessionId>,
    selection: Option<Selection>,
    catalog: Option<Catalog>,
    transfers: HashMap<String, TrackedFile>,
    error: Option<FileError>,
}

#[derive(Default)]
struct Selection {
    paths: Vec<PathBuf>,
    clipboard_images: Vec<Arc<[u8]>>,
    caption: text_editor::Content,
}

#[derive(Default)]
struct Catalog {
    query: String,
    page: Option<FilePage>,
    reading: Option<SessionId>,
}

struct TrackedFile {
    target: FileTarget,
    ticket: SessionId,
    operation: FileOperation,
    automatic: bool,
    status: FileStatus,
}

impl State {
    pub(super) fn set_destination(&mut self, destination: Option<Destination>) {
        if self.destination == destination {
            return;
        }
        if self.destination.as_ref().map(|room| room.session_id)
            != destination.as_ref().map(|room| room.session_id)
        {
            self.transfers.clear();
        }
        self.images.invalidate(|_| true);
        self.view_id = destination.as_ref().map(|_| SessionId::unique());
        self.destination = destination;
        self.picker = None;
        self.sending = None;
        self.selection = None;
        self.catalog = None;
        self.error = None;
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.images.is_open() || self.selection.is_some() || self.catalog.is_some()
    }

    pub(super) fn accepts_drop(&self) -> bool {
        self.sending.is_none() && self.catalog.is_none() && !self.images.is_open()
    }

    pub(super) fn is_sending(&self) -> bool {
        self.sending.is_some()
    }

    pub(super) fn forget_local_copy(&mut self, attachment_id: &str) {
        self.images
            .invalidate(|target| target.file_id == attachment_id);
        if self.transfers.get(attachment_id).is_some_and(|file| {
            matches!(
                file.status,
                FileStatus::Downloaded
                    | FileStatus::Verified
                    | FileStatus::Failed {
                        operation: FileOperation::Verify | FileOperation::Reveal,
                        ..
                    }
            )
        }) {
            self.transfers.remove(attachment_id);
        }
    }

    pub(super) fn error(&self) -> Option<&FileError> {
        self.error.as_ref().filter(|_| !self.dialog_open())
    }

    pub(super) fn update(&mut self, message: Message) -> Option<FileRequest> {
        let Some(destination) = self.destination.as_ref() else {
            if matches!(message, Message::Dropped(_)) {
                self.error = Some(FileError::DestinationChanged);
            }
            return None;
        };
        let ticket = SessionId::unique();
        let action = match message {
            Message::Pick
                if self.picker.is_none() && !self.is_sending() && self.catalog.is_none() =>
            {
                self.picker = Some(ticket);
                FileAction::Pick
            }
            Message::PasteImage if self.picker.is_none() && self.accepts_drop() => {
                self.picker = Some(ticket);
                FileAction::PasteImage
            }
            Message::Dropped(path) if !self.is_sending() && self.catalog.is_none() => {
                self.select(vec![path]);
                return None;
            }
            Message::Remove(index) if !self.is_sending() => {
                if let Some(selection) = &mut self.selection {
                    if index < selection.paths.len() {
                        selection.paths.remove(index);
                    } else if let Some(image_index) = index.checked_sub(selection.paths.len())
                        && image_index < selection.clipboard_images.len()
                    {
                        selection.clipboard_images.remove(image_index);
                    }
                    self.error = None;
                }
                return None;
            }
            Message::Caption(action) if !self.is_sending() => {
                if let Some(selection) = &mut self.selection {
                    selection.caption.perform(action);
                    self.error = None;
                }
                return None;
            }
            Message::Send if !self.is_sending() && self.picker.is_none() => {
                let selection = self.selection.as_ref().filter(|files| {
                    !files.paths.is_empty() || !files.clipboard_images.is_empty()
                })?;
                self.sending = Some(ticket);
                FileAction::Send {
                    paths: selection.paths.clone(),
                    clipboard_images: selection.clipboard_images.clone(),
                    caption: selection.caption.text(),
                }
            }
            Message::List
                if self.selection.is_none() && self.picker.is_none() && self.catalog.is_none() =>
            {
                self.catalog = Some(Catalog {
                    reading: Some(ticket),
                    ..Catalog::default()
                });
                FileAction::List {
                    query: String::new(),
                    page: 0,
                }
            }
            Message::Query(query) => {
                if let Some(catalog) = &mut self.catalog {
                    catalog.query = query;
                }
                return None;
            }
            Message::Find | Message::Previous | Message::Next => {
                let catalog = self
                    .catalog
                    .as_mut()
                    .filter(|catalog| catalog.reading.is_none())?;
                let page = match message {
                    Message::Previous => catalog.page.as_ref()?.number.checked_sub(1)?,
                    Message::Next => {
                        let page = catalog.page.as_ref()?;
                        (page.number + 1 < page.pages).then_some(page.number + 1)?
                    }
                    _ => 0,
                };
                catalog.reading = Some(ticket);
                FileAction::List {
                    query: catalog.query.clone(),
                    page,
                }
            }
            Message::File(target, operation) => {
                if matches!(operation, FileOperation::Download | FileOperation::Verify) {
                    self.transfers.insert(
                        target.file_id.clone(),
                        TrackedFile {
                            target: target.clone(),
                            ticket,
                            operation,
                            automatic: false,
                            status: FileStatus::Queued,
                        },
                    );
                }
                FileAction::File { target, operation }
            }
            Message::Close if self.images.is_open() => {
                self.images.close();
                return None;
            }
            Message::Close if !self.is_sending() => {
                self.selection = None;
                self.catalog = None;
                self.picker = None;
                self.error = None;
                return None;
            }
            _ => return None,
        };
        self.error = None;
        Some(FileRequest {
            destination: destination.clone(),
            ticket,
            action,
        })
    }

    pub(super) fn reject(&mut self, ticket: SessionId, error: FileError) {
        if self.picker == Some(ticket) {
            self.picker = None;
        }
        if self.sending == Some(ticket) {
            self.sending = None;
        }
        if let Some(catalog) = &mut self.catalog
            && catalog.reading == Some(ticket)
        {
            catalog.reading = None;
        }
        if let Some(file) = self
            .transfers
            .values_mut()
            .find(|file| file.ticket == ticket)
        {
            file.status = FileStatus::Failed {
                operation: file.operation,
                error,
            };
        }
        self.error = Some(error);
    }

    pub(super) fn apply(&mut self, event: FileEvent) {
        let Some(destination) = self.destination.as_ref() else {
            return;
        };
        if destination.session_id != event.destination.session_id
            || destination.room_id != event.destination.room_id
        {
            return;
        }
        let same_channel = destination.channel == event.destination.channel;
        match event.update {
            FileUpdate::Pasted(result) if same_channel && self.picker == Some(event.ticket) => {
                self.picker = None;
                match result {
                    Ok(Some(image)) => self.select_image(image),
                    Ok(None) => {}
                    Err(error) => self.error = Some(error),
                }
            }
            FileUpdate::Picked(result) if same_channel && self.picker == Some(event.ticket) => {
                self.picker = None;
                match result {
                    Ok(paths) if !paths.is_empty() => self.select(paths),
                    Ok(_) => {}
                    Err(error) => self.error = Some(error),
                }
            }
            FileUpdate::Sent(result) if same_channel && self.sending == Some(event.ticket) => {
                self.sending = None;
                match result {
                    Ok(()) => self.selection = None,
                    Err(error) => self.error = Some(error),
                }
            }
            FileUpdate::Listed(result) if same_channel => {
                if let Some(catalog) = &mut self.catalog
                    && catalog.reading == Some(event.ticket)
                {
                    catalog.reading = None;
                    match result {
                        Ok(page) => catalog.page = Some(page),
                        Err(error) => self.error = Some(error),
                    }
                }
            }
            FileUpdate::Automatic { target } => {
                if self.transfers.get(&target.file_id).is_some_and(|file| {
                    file.target == target
                        && !file.automatic
                        && file.operation == FileOperation::Download
                        && matches!(
                            file.status,
                            FileStatus::Queued
                                | FileStatus::Downloading { .. }
                                | FileStatus::Saving
                        )
                }) {
                    return;
                }
                self.transfers.insert(
                    target.file_id.clone(),
                    TrackedFile {
                        target,
                        ticket: event.ticket,
                        operation: FileOperation::Download,
                        automatic: true,
                        status: FileStatus::Queued,
                    },
                );
            }
            FileUpdate::File { target, status } => {
                if let FileStatus::Failed { operation, error } = status
                    && (operation == FileOperation::Reveal
                        || self
                            .transfers
                            .get(&target.file_id)
                            .is_some_and(|file| !file.automatic && file.ticket == event.ticket))
                {
                    self.error = Some(error);
                }
                if let Some(file) = self.transfers.get_mut(&target.file_id)
                    && file.target == target
                    && (file.ticket == event.ticket
                        || matches!(
                            status,
                            FileStatus::Failed {
                                operation: FileOperation::Reveal,
                                ..
                            }
                        ))
                {
                    if status == FileStatus::Downloaded && file.status != status {
                        self.images.invalidate(|candidate| candidate == &target);
                    }
                    file.status = status;
                }
            }
            _ => {}
        }
    }

    pub(super) fn image(
        &mut self,
        action: images::Action,
        backend: &dyn campfire_application::chat::room_files::AttachmentImages,
    ) -> iced::Task<Message> {
        self.images.update(action, self.view_id, backend)
    }
    pub(super) fn deleted(&mut self, message: &RoomMessage) {
        self.images.invalidate(|target| {
            target.message.author_id == message.author_id && target.message.message_id == message.id
        });
    }

    fn select(&mut self, paths: Vec<PathBuf>) {
        let image_count = self
            .selection
            .as_ref()
            .map_or(0, |selected| selected.clipboard_images.len());
        let mut combined = self
            .selection
            .as_ref()
            .map_or_else(Vec::new, |selected| selected.paths.clone());
        for path in paths {
            if path.is_absolute() && !combined.contains(&path) {
                combined.push(path);
                if combined.len().saturating_add(image_count) > MAX_ATTACHMENTS {
                    self.error = Some(FileError::TooManyFiles);
                    return;
                }
            }
        }
        if combined.is_empty() {
            self.error = Some(FileError::NoFiles);
            return;
        }
        self.selection.get_or_insert_with(Selection::default).paths = combined;
        self.error = None;
    }

    fn select_image(&mut self, image: Arc<[u8]>) {
        let selection = self.selection.get_or_insert_with(Selection::default);
        if selection
            .paths
            .len()
            .saturating_add(selection.clipboard_images.len())
            >= MAX_ATTACHMENTS
        {
            self.error = Some(FileError::TooManyFiles);
            return;
        }
        selection.clipboard_images.push(image);
        self.error = None;
    }

    pub(super) fn view<'a>(
        &'a self,
        copy: RoomFilesCopy,
        room_title: &str,
        channel_label: &'static str,
    ) -> Option<Element<'a, Message>> {
        if let Some(viewer) = self.images.viewer(copy) {
            return Some(viewer);
        }
        if let Some(selection) = &self.selection {
            let editable = !self.is_sending();
            let mut paths = column![].spacing(7);
            for (index, path) in selection.paths.iter().enumerate() {
                paths = paths.push(
                    row![
                        text(
                            path.file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy()
                        )
                        .width(Length::Fill),
                        appearance::icon_button(
                            appearance::Icon::Close,
                            appearance::MUTED,
                            copy.remove,
                            editable.then_some(Message::Remove(index)),
                        ),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                );
            }
            for (index, _) in selection.clipboard_images.iter().enumerate() {
                paths = paths.push(
                    row![
                        text(format!("{} {}.png", copy.clipboard_image, index + 1))
                            .width(Length::Fill),
                        appearance::icon_button(
                            appearance::Icon::Close,
                            appearance::MUTED,
                            copy.remove,
                            editable.then_some(Message::Remove(selection.paths.len() + index)),
                        ),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                );
            }
            let caption = text_editor(&selection.caption)
                .style(appearance::fields::text_editor)
                .placeholder(copy.caption)
                .height(90);
            let caption = if editable {
                caption.on_action(Message::Caption)
            } else {
                caption
            };
            let mut dialog = column![
                row![
                    text(copy.title).size(21).width(Length::Fill),
                    appearance::icon_button(
                        appearance::Icon::Close,
                        appearance::MUTED,
                        copy.close,
                        editable.then_some(Message::Close),
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                text(format!("{room_title} / #{channel_label}"))
                    .size(13)
                    .color(appearance::MUTED),
                scrollable(paths)
                    .style(appearance::fields::scrollable)
                    .height(140),
                caption,
            ]
            .spacing(10)
            .width(Length::Fill);
            if let Some(error) = &self.error {
                dialog = dialog.push(text((copy.error)(error)));
            }
            if !editable {
                dialog = dialog.push(text(copy.queued));
            }
            return Some(
                container(
                    dialog.push(
                        row![
                            button(copy.attach).style(appearance::quiet).on_press_maybe(
                                (editable && self.picker.is_none()).then_some(Message::Pick)
                            ),
                            space::horizontal(),
                            button(copy.cancel)
                                .style(appearance::quiet)
                                .on_press_maybe(editable.then_some(Message::Close)),
                            button(copy.send).style(appearance::accent).on_press_maybe(
                                (editable
                                    && self.picker.is_none()
                                    && (!selection.paths.is_empty()
                                        || !selection.clipboard_images.is_empty()))
                                .then_some(Message::Send)
                            ),
                        ]
                        .spacing(8),
                    ),
                )
                .padding(20)
                .width(Length::Fill)
                .max_width(560)
                .style(appearance::dialog)
                .into(),
            );
        }
        let catalog = self.catalog.as_ref()?;
        let ready = catalog.reading.is_none();
        let mut panel = column![
            row![
                text(copy.room_files).size(21).width(Length::Fill),
                appearance::icon_button(
                    appearance::Icon::Close,
                    appearance::MUTED,
                    copy.close,
                    Some(Message::Close),
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text_input(copy.query, &catalog.query)
                    .style(appearance::fields::text_input)
                    .on_input(Message::Query)
                    .on_submit_maybe(ready.then_some(Message::Find)),
                button(copy.find)
                    .style(appearance::accent)
                    .on_press_maybe(ready.then_some(Message::Find)),
            ]
            .spacing(8),
        ]
        .width(Length::Fill)
        .spacing(10);
        if let Some(error) = &self.error {
            panel = panel.push(text((copy.error)(error)));
        }
        if !ready {
            panel = panel.push(text(copy.loading));
        }
        if let Some(page) = &catalog.page {
            let mut entries = column![].spacing(10);
            for entry in &page.entries {
                entries = entries.push(
                    column![
                        text(&entry.author),
                        self.file_rows(&entry.message, &entry.files, entry.own, copy, ready),
                    ]
                    .spacing(4),
                );
            }
            if page.entries.is_empty() {
                entries = entries.push(text(copy.no_files));
            }
            panel = panel
                .push(
                    scrollable(entries)
                        .style(appearance::fields::scrollable)
                        .height(275),
                )
                .push(
                    row![
                        space::horizontal(),
                        button(copy.previous)
                            .style(appearance::quiet)
                            .on_press_maybe(
                                (ready && page.number > 0).then_some(Message::Previous)
                            ),
                        text(format!("{} / {}", page.number + 1, page.pages)),
                        button(copy.next).style(appearance::quiet).on_press_maybe(
                            (ready && page.number + 1 < page.pages).then_some(Message::Next)
                        ),
                        space::horizontal(),
                    ]
                    .align_y(Alignment::Center)
                    .spacing(8),
                );
        }
        Some(
            container(panel)
                .padding(20)
                .width(Length::Fill)
                .max_width(640)
                .style(appearance::dialog)
                .into(),
        )
    }

    pub(super) fn attachments<'a>(
        &'a self,
        message: &'a RoomMessage,
        copy: RoomFilesCopy,
        enabled: bool,
    ) -> Element<'a, Message> {
        self.file_rows(
            &MessageTarget::from(message),
            &message.attachments,
            message.own,
            copy,
            enabled,
        )
    }

    fn file_rows<'a>(
        &'a self,
        message: &MessageTarget,
        files: &'a [FileInfo],
        own: bool,
        copy: RoomFilesCopy,
        enabled: bool,
    ) -> Element<'a, Message> {
        let mut rows = column![].spacing(5);
        for file in files {
            let target = FileTarget {
                message: message.clone(),
                file_id: file.id.clone(),
            };
            let tracked = self
                .transfers
                .get(&file.id)
                .filter(|entry| entry.target == target);
            let status = tracked.map(|entry| entry.status);
            let local = own
                || self.images.has_local(&target, file)
                || matches!(
                    status,
                    Some(
                        FileStatus::Downloaded
                            | FileStatus::Verified
                            | FileStatus::Failed {
                                operation: FileOperation::Verify,
                                ..
                            }
                    )
                );
            let preview = self
                .view_id
                .filter(|_| campfire_application::chat::room_files::supports_image(&file.name))
                .map(|view_id| {
                    (
                        view_id,
                        images::Source {
                            target: target.clone(),
                            file: file.clone(),
                            own,
                        },
                    )
                });
            let name: Element<'a, Message> =
                if let Some((view_id, source)) = preview.as_ref().filter(|_| local) {
                    button(text(&file.name))
                        .style(appearance::link)
                        .padding(0)
                        .on_press(Message::Image(images::Action::Expand(
                            *view_id,
                            source.clone(),
                        )))
                        .into()
                } else {
                    text(&file.name).into()
                };
            let mut file_row = row![container(name).width(Length::Fill), text(size(file.size))]
                .align_y(Alignment::Center)
                .spacing(6);
            let active = matches!(
                status,
                Some(FileStatus::Queued | FileStatus::Downloading { .. } | FileStatus::Saving)
            );
            if let Some(status) = status {
                let label = match status {
                    FileStatus::Queued => Some(copy.queued.into()),
                    FileStatus::Downloading { received, total } => {
                        Some(format!("{} / {}", size(received), size(total)))
                    }
                    FileStatus::Saving => Some(copy.saving.into()),
                    FileStatus::Downloaded => Some(copy.downloaded.into()),
                    FileStatus::Verified => Some(copy.verified.into()),
                    FileStatus::Cancelled => Some(copy.cancelled.into()),
                    _ => None,
                };
                if let Some(label) = label {
                    file_row = file_row.push(text(label));
                }
            }
            if active {
                if tracked.is_some_and(|entry| entry.operation == FileOperation::Download)
                    && status != Some(FileStatus::Saving)
                {
                    file_row =
                        file_row.push(button(copy.cancel).style(appearance::quiet).on_press_maybe(
                            enabled.then_some(Message::File(target, FileOperation::Cancel)),
                        ));
                }
            } else if local {
                if !own {
                    file_row =
                        file_row.push(button(copy.verify).style(appearance::quiet).on_press_maybe(
                            enabled.then_some(Message::File(target.clone(), FileOperation::Verify)),
                        ));
                }
                file_row =
                    file_row.push(button(copy.reveal).style(appearance::quiet).on_press_maybe(
                        enabled.then_some(Message::File(target, FileOperation::Reveal)),
                    ));
            } else {
                let label = if matches!(
                    status,
                    Some(FileStatus::Cancelled | FileStatus::Failed { .. })
                ) {
                    copy.retry
                } else {
                    copy.download
                };
                file_row = file_row.push(button(label).style(appearance::quiet).on_press_maybe(
                    enabled.then_some(Message::File(target, FileOperation::Download)),
                ));
            }
            rows = if let Some((session, source)) = preview {
                rows.push(
                    self.images.inline(
                        file_row.into(),
                        session,
                        source,
                        tracked
                            .filter(|file| file.status == FileStatus::Downloaded)
                            .map(|file| file.ticket),
                    ),
                )
            } else {
                rows.push(file_row)
            };
        }
        rows.into()
    }
}

pub(super) fn size(bytes: u64) -> String {
    use crate::localization::tr;

    const KIBIBYTE: u64 = 1 << 10;
    const MEBIBYTE: u64 = 1 << 20;
    const GIBIBYTE: u64 = 1 << 30;
    let amount = |unit| bytes as f64 / unit as f64;
    match bytes {
        GIBIBYTE.. => tr!(file_size_gib, amount = amount(GIBIBYTE)),
        MEBIBYTE.. => tr!(file_size_mib, amount = amount(MEBIBYTE)),
        KIBIBYTE.. => tr!(file_size_kib, amount = amount(KIBIBYTE)),
        _ => tr!(file_size_bytes, bytes = bytes),
    }
}

pub(super) fn file_drop() -> Subscription<super::Message> {
    iced::event::listen_with(|event, _, id| match event {
        iced::Event::Window(iced::window::Event::FileHovered(_)) => {
            Some(super::Message::DropHover(id, true))
        }
        iced::Event::Window(iced::window::Event::FilesHoveredLeft) => {
            Some(super::Message::DropHover(id, false))
        }
        iced::Event::Window(iced::window::Event::FileDropped(path)) => {
            Some(super::Message::DropFile(id, path))
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::room::TextChannel;

    fn destination(channel: TextChannel) -> Destination {
        Destination {
            room_id: "room".into(),
            session_id: SessionId::unique(),
            channel,
        }
    }

    fn paste_image(state: &mut State, bytes: Arc<[u8]>) {
        let request = state.update(Message::PasteImage).unwrap();
        state.apply(FileEvent {
            destination: request.destination,
            ticket: request.ticket,
            update: FileUpdate::Pasted(Ok(Some(bytes))),
        });
    }

    #[test]
    fn pasted_image_needs_confirmation_and_survives_failed_send() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let image: Arc<[u8]> = [1, 2, 3].into();
        paste_image(&mut state, image.clone());
        assert!(state.dialog_open());
        assert!(!state.is_sending());
        let request = state.update(Message::Send).unwrap();
        assert!(
            matches!(request.action, FileAction::Send { paths, clipboard_images, .. }
            if paths.is_empty() && clipboard_images == [image.clone()])
        );
        state.reject(request.ticket, FileError::Busy);
        let retry = state.update(Message::Send).unwrap();
        assert!(
            matches!(retry.action, FileAction::Send { clipboard_images, .. }
            if clipboard_images == [image])
        );
    }

    #[test]
    fn clipboard_result_cannot_cross_channel_or_reopen_cancelled_dialog() {
        for cancel in [false, true] {
            let mut state = State::default();
            let original = destination(TextChannel::General);
            state.set_destination(Some(original.clone()));
            let request = state.update(Message::PasteImage).unwrap();
            assert!(state.update(Message::PasteImage).is_none());
            if cancel {
                state.update(Message::Close);
            } else {
                state.set_destination(Some(Destination {
                    channel: TextChannel::Games,
                    ..original.clone()
                }));
                state.set_destination(Some(original));
            }
            state.apply(FileEvent {
                destination: request.destination,
                ticket: request.ticket,
                update: FileUpdate::Pasted(Ok(Some([1, 2, 3].into()))),
            });
            assert!(!state.dialog_open());
        }
    }

    #[test]
    fn ordinary_text_clipboard_keeps_attachment_dialog_closed() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let request = state.update(Message::PasteImage).unwrap();
        state.apply(FileEvent {
            destination: request.destination,
            ticket: request.ticket,
            update: FileUpdate::Pasted(Ok(None)),
        });
        assert!(!state.dialog_open());
        assert!(state.error().is_none());
    }

    #[test]
    fn image_and_file_selection_share_the_limit_and_remove_correct_item() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        state.update(Message::Dropped(std::env::temp_dir().join("selected-file")));
        for index in 0..MAX_ATTACHMENTS - 1 {
            paste_image(&mut state, vec![index as u8].into());
        }
        paste_image(&mut state, [255].into());
        assert_eq!(state.error, Some(FileError::TooManyFiles));
        state.update(Message::Remove(1));
        let selection = state.selection.as_ref().unwrap();
        assert_eq!(selection.paths.len(), 1);
        assert_eq!(selection.clipboard_images.len(), MAX_ATTACHMENTS - 2);
        assert_eq!(selection.clipboard_images[0].as_ref(), &[1]);
        paste_image(&mut state, [255].into());
        assert!(state.error.is_none());
        state.update(Message::Close);
        assert!(!state.dialog_open());
        assert!(state.update(Message::Send).is_none());
    }

    #[test]
    fn picker_result_cannot_reopen_after_leaving_and_returning_to_a_channel() {
        let mut state = State::default();
        let original = destination(TextChannel::General);
        state.set_destination(Some(original.clone()));
        let request = state.update(Message::Pick).unwrap();
        state.set_destination(Some(Destination {
            channel: TextChannel::Games,
            ..original.clone()
        }));
        state.set_destination(Some(original));
        state.apply(FileEvent {
            destination: request.destination,
            ticket: request.ticket,
            update: FileUpdate::Picked(Ok(vec![std::env::temp_dir().join("chosen-file")])),
        });
        assert!(!state.dialog_open());
    }

    #[test]
    fn full_room_queue_keeps_selected_files_available_for_retry() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let path = std::env::temp_dir().join("dropped-file");
        assert!(state.update(Message::Dropped(path.clone())).is_none());
        let initial = state.update(Message::Send).unwrap();
        state.reject(
            initial.ticket,
            FileError::Queue(campfire_application::session::QueueUnavailable::Full),
        );
        let retry = state.update(Message::Send).unwrap();
        assert!(matches!(retry.action, FileAction::Send { paths, .. } if paths == [path]));
    }
}
