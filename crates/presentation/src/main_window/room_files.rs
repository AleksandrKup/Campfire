//! Iced state for confirming attachment sends and browsing room files.

mod images;
use super::appearance;
use campfire_application::{
    chat::{
        room_actions::MessageTarget,
        room_files::{
            Destination, FileAction, FileError, FileEvent, FileFilter, FileInfo, FileOperation,
            FilePage, FileRequest, FileStatus, FileTarget, FileUpdate, MAX_ATTACHMENTS,
            OutgoingFile, TransferDetails,
        },
    },
    room::{RoomMessage, TextChannel},
    session::SessionId,
};
use iced::{
    Alignment, Element, Length, Subscription,
    widget::{
        button, column, container, row, scrollable, sensor, space, text, text_editor, text_input,
    },
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_CACHED_FILES: usize = 256;

#[derive(Clone, Copy)]
pub struct RoomFilesCopy {
    pub filter: fn(FileFilter) -> &'static str,
    pub jump: &'static str,
    pub upload: &'static str,
    pub complete: &'static str,
    pub per_second: fn(&str) -> String,
    pub resumed: fn(&str) -> String,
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
    Media(super::chat_media::Message),
    Jump(MessageTarget, TextChannel),
    Filter(FileFilter),
    Inspect(SessionId, FileTarget, Surface, bool),
    CancelUpload(String, String),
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

#[derive(Clone, Copy, Debug)]
pub(super) enum Surface {
    Chat,
    Catalog,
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
    cache_order: VecDeque<(String, SessionId)>,
    uploads: Vec<OutgoingFile>,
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
    filter: FileFilter,
    query: String,
    listed_query: String,
    page: Option<FilePage>,
    reading: Option<CatalogRead>,
    pagination: Pagination,
    deleted_while_reading: HashSet<MessageTarget>,
}

#[derive(Default, PartialEq, Eq)]
enum Pagination {
    #[default]
    Current,
    Refresh,
    // Keep entries readable after a failed refresh, but don't skip shifted rows.
    Stale,
}

struct CatalogRead {
    ticket: SessionId,
    query: String,
    filter: FileFilter,
}

impl Catalog {
    fn ready(&self) -> bool {
        self.reading.is_none() && self.pagination != Pagination::Refresh
    }

    fn start(
        &mut self,
        ticket: SessionId,
        query: String,
        page: usize,
        filter: FileFilter,
    ) -> FileAction {
        if self.pagination == Pagination::Refresh {
            self.pagination = Pagination::Stale;
        }
        self.reading = Some(CatalogRead {
            ticket,
            query: query.clone(),
            filter,
        });
        FileAction::List {
            query,
            page,
            filter,
        }
    }

    fn finish(&mut self, ticket: SessionId) -> Option<CatalogRead> {
        self.reading.take_if(|read| read.ticket == ticket)
    }
}

struct TrackedFile {
    target: FileTarget,
    ticket: SessionId,
    operation: FileOperation,
    automatic: bool,
    status: FileStatus,
    details: Option<TransferDetails>,
    retry_after: Option<Instant>,
    visible: [bool; 2],
}

impl State {
    fn visibility(&self, target: &FileTarget) -> [bool; 2] {
        self.transfers
            .get(&target.file_id)
            .filter(|file| file.target == *target)
            .map_or([false; 2], |file| file.visible)
    }

    // An operation gets a fresh ticket when restarted. Expiring an older cache
    // entry for the same file must never cancel or hide the new transfer.
    fn remember_cached_file(&mut self, id: String, ticket: SessionId) {
        self.cache_order.push_back((id, ticket));
        if self.cache_order.len() > MAX_CACHED_FILES {
            // A visible row won't receive another on_show until it scrolls away.
            // Keep the hard cap even when every row is visible, without re-querying.
            let index = self
                .cache_order
                .iter()
                .position(|(id, ticket)| {
                    self.transfers
                        .get(id)
                        .is_none_or(|file| file.ticket != *ticket || !file.visible.contains(&true))
                })
                .unwrap_or(0);
            if let Some((old_id, old_ticket)) = self.cache_order.remove(index)
                && self
                    .transfers
                    .get(&old_id)
                    .is_some_and(|file| file.ticket == old_ticket)
            {
                self.transfers.remove(&old_id);
            }
        }
    }

    pub(super) fn set_destination(&mut self, destination: Option<Destination>) {
        if self.destination == destination {
            return;
        }
        if self.destination.as_ref().map(|room| room.session_id)
            != destination.as_ref().map(|room| room.session_id)
        {
            self.transfers.clear();
            self.cache_order.clear();
            self.uploads.clear();
        } else {
            for file in self.transfers.values_mut() {
                file.visible = [false; 2];
            }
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
        self.picker.is_none()
            && self.sending.is_none()
            && self.catalog.is_none()
            && !self.images.is_open()
    }

    pub(super) fn is_sending(&self) -> bool {
        self.sending.is_some()
    }

    pub(super) fn needs_poll(&self) -> bool {
        self.catalog
            .as_ref()
            .is_some_and(|catalog| catalog.pagination == Pagination::Refresh)
            || self
                .transfers
                .values()
                .any(|file| file.retry_after.is_some())
    }

    /// Coalesce catalog invalidations and retry local lookups, one request per UI tick.
    pub(super) fn poll(&mut self) -> Option<FileRequest> {
        let destination = self.destination.clone()?;
        if let Some(catalog) = self
            .catalog
            .as_mut()
            .filter(|catalog| catalog.pagination == Pagination::Refresh)
        {
            let ticket = SessionId::unique();
            let number = catalog.page.as_ref()?.number;
            return Some(FileRequest {
                destination,
                ticket,
                action: catalog.start(ticket, catalog.listed_query.clone(), number, catalog.filter),
            });
        }
        let file = self.transfers.values_mut().find(|file| {
            file.operation == FileOperation::Locate
                && file
                    .retry_after
                    .is_some_and(|deadline| Instant::now() >= deadline)
        })?;
        file.retry_after = None;
        Some(FileRequest {
            destination,
            ticket: file.ticket,
            action: FileAction::File {
                target: file.target.clone(),
                operation: FileOperation::Locate,
            },
        })
    }

    pub(super) fn forget_local_copy(&mut self, attachment_id: &str) {
        self.images
            .invalidate(|target| target.file_id == attachment_id);
        if self.transfers.get(attachment_id).is_some_and(|file| {
            matches!(
                file.status,
                FileStatus::Downloaded
                    | FileStatus::Verified
                    | FileStatus::Revealed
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
        if self.destination.is_none() {
            if matches!(message, Message::Dropped(_)) {
                self.error = Some(FileError::DestinationChanged);
            }
            return None;
        }
        let ticket = SessionId::unique();
        let action = match message {
            Message::Pick if self.accepts_drop() => {
                self.picker = Some(ticket);
                FileAction::Pick
            }
            Message::PasteImage if self.accepts_drop() => {
                self.picker = Some(ticket);
                FileAction::PasteImage
            }
            Message::Dropped(path) if self.accepts_drop() => {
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
                self.catalog.insert(Catalog::default()).start(
                    ticket,
                    String::new(),
                    0,
                    FileFilter::All,
                )
            }
            Message::Query(query) => {
                if let Some(catalog) = &mut self.catalog {
                    catalog.query = query;
                }
                return None;
            }
            Message::Find | Message::Previous | Message::Next | Message::Filter(_) => {
                let catalog = self.catalog.as_mut().filter(|catalog| catalog.ready())?;
                let page = match message {
                    Message::Previous | Message::Next
                        if catalog.pagination != Pagination::Current =>
                    {
                        return None;
                    }
                    Message::Previous => catalog.page.as_ref()?.number.checked_sub(1)?,
                    Message::Next => {
                        let page = catalog.page.as_ref()?;
                        (page.number + 1 < page.pages).then_some(page.number + 1)?
                    }
                    _ => 0,
                };
                let filter = match message {
                    Message::Filter(filter) => filter,
                    _ => catalog.filter,
                };
                let query = match message {
                    Message::Next | Message::Previous => &catalog.listed_query,
                    _ => &catalog.query,
                };
                catalog.start(ticket, query.clone(), page, filter)
            }
            Message::CancelUpload(file_id, recipient) => {
                FileAction::CancelUpload { file_id, recipient }
            }
            Message::Inspect(view, target, surface, shown) if self.view_id == Some(view) => {
                if let Some(file) = self.transfers.get_mut(&target.file_id) {
                    if file.target == target {
                        file.visible[surface as usize] = shown;
                    }
                    return None;
                }
                if !shown {
                    return None;
                }
                let mut visible = [false; 2];
                visible[surface as usize] = true;
                self.transfers.insert(
                    target.file_id.clone(),
                    TrackedFile {
                        target: target.clone(),
                        ticket,
                        operation: FileOperation::Locate,
                        automatic: false,
                        status: FileStatus::Missing,
                        details: None,
                        retry_after: None,
                        visible,
                    },
                );
                self.remember_cached_file(target.file_id.clone(), ticket);
                return Some(FileRequest {
                    destination: self.destination.clone()?,
                    ticket,
                    action: FileAction::File {
                        target,
                        operation: FileOperation::Locate,
                    },
                });
            }
            Message::File(target, operation) => {
                if matches!(operation, FileOperation::Download | FileOperation::Verify) {
                    let visible = self.visibility(&target);
                    self.transfers.insert(
                        target.file_id.clone(),
                        TrackedFile {
                            target: target.clone(),
                            ticket,
                            operation,
                            automatic: false,
                            status: FileStatus::Queued,
                            details: None,
                            retry_after: None,
                            visible,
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
                if self.catalog.take().is_some() {
                    self.images.hide(Surface::Catalog, |_| true);
                    for file in self.transfers.values_mut() {
                        file.visible[Surface::Catalog as usize] = false;
                    }
                }
                self.picker = None;
                self.error = None;
                return None;
            }
            _ => return None,
        };
        self.error = None;
        Some(FileRequest {
            destination: self.destination.clone()?,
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
            && catalog.finish(ticket).is_some()
        {
            catalog.deleted_while_reading.clear();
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
            if file.operation == FileOperation::Locate {
                file.retry_after = retry_lookup(error);
                return;
            }
            let id = file.target.file_id.clone();
            self.remember_cached_file(id, ticket);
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
            FileUpdate::Uploads(uploads) => self.uploads = uploads,
            FileUpdate::Transfer { target, details } => {
                if let Some(file) = self.transfers.get_mut(&target.file_id)
                    && file.target == target
                    && file.ticket == event.ticket
                {
                    file.details = Some(details);
                }
            }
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
                    && let Some(read) = catalog.finish(event.ticket)
                {
                    match result {
                        Ok(mut page) => {
                            page.entries.retain(|entry| {
                                !catalog.deleted_while_reading.contains(&entry.message)
                            });
                            catalog.pagination =
                                if page.pages > 1 && !catalog.deleted_while_reading.is_empty() {
                                    Pagination::Refresh
                                } else {
                                    Pagination::Current
                                };
                            catalog.listed_query = read.query;
                            catalog.filter = read.filter;
                            for file in self.transfers.values_mut() {
                                if file.visible[Surface::Catalog as usize]
                                    && !page
                                        .entries
                                        .iter()
                                        .any(|entry| entry.message == file.target.message)
                                {
                                    file.visible[Surface::Catalog as usize] = false;
                                }
                            }
                            self.images.hide(Surface::Catalog, |target| {
                                !page.entries.iter().any(|entry| {
                                    entry.message == target.message
                                        && entry.files.iter().any(|file| file.id == target.file_id)
                                })
                            });
                            catalog.page = Some(page);
                        }
                        Err(error) => self.error = Some(error),
                    }
                    catalog.deleted_while_reading.clear();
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
                let visible = self.visibility(&target);
                self.transfers.insert(
                    target.file_id.clone(),
                    TrackedFile {
                        target,
                        ticket: event.ticket,
                        operation: FileOperation::Download,
                        automatic: true,
                        status: FileStatus::Queued,
                        details: None,
                        retry_after: None,
                        visible,
                    },
                );
            }
            FileUpdate::File { target, status } => {
                if let FileStatus::Failed { operation, error } = status
                    && operation != FileOperation::Locate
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
                    let finished = file.operation != FileOperation::Locate
                        && file.ticket == event.ticket
                        && active_transfer(file.status)
                        && !active_transfer(status);
                    file.status = status;
                    file.retry_after = match status {
                        FileStatus::Failed {
                            operation: FileOperation::Locate,
                            error,
                        } => retry_lookup(error),
                        _ => None,
                    };
                    if finished {
                        self.remember_cached_file(target.file_id, event.ticket);
                    }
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
        self.forget_message(MessageTarget::from(message));
    }

    fn forget_message(&mut self, message: MessageTarget) {
        self.images.invalidate(|target| target.message == message);
        self.transfers
            .retain(|_, file| file.target.message != message);
        if let Some(catalog) = &mut self.catalog {
            if let Some(page) = &mut catalog.page {
                page.entries.retain(|entry| entry.message != message);
                // Even a deletion on another page can shift this page's offsets.
                if page.pages > 1 {
                    catalog.pagination = if catalog.reading.is_some() {
                        Pagination::Stale
                    } else {
                        Pagination::Refresh
                    };
                }
            }
            if catalog.reading.is_some() {
                catalog.deleted_while_reading.insert(message);
            }
        }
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
        media: &'a super::chat_media::Panel,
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
        let ready = catalog.ready();
        let can_page = ready && catalog.pagination == Pagination::Current;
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
        panel = panel.push(
            row(FileFilter::ALL.into_iter().map(|filter| {
                button((copy.filter)(filter))
                    .style(if catalog.filter == filter {
                        appearance::accent
                    } else {
                        appearance::quiet
                    })
                    .on_press_maybe(ready.then_some(Message::Filter(filter)))
                    .into()
            }))
            .spacing(5),
        );
        if let Some(error) = &self.error {
            panel = panel.push(text((copy.error)(error)));
        }
        if !ready {
            panel = panel.push(text(copy.loading));
        }
        if let Some(page) = &catalog.page {
            let mut entries = column![].spacing(10);
            for entry in &page.entries {
                let mut item = column![
                    row![
                        text(&entry.author).width(Length::Fill),
                        text(super::chat::archive_timestamp(entry.timestamp))
                            .size(12)
                            .color(appearance::MUTED),
                        appearance::icon_button(
                            appearance::Icon::Chat,
                            appearance::MUTED,
                            copy.jump,
                            Some(Message::Jump(entry.message.clone(), entry.channel))
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                ]
                .spacing(4);
                if let Some(payload) = &entry.media_payload
                    && let Some(destination) = &self.destination
                {
                    item = item.push(
                        media
                            .inline(destination.session_id, payload)
                            .map(Message::Media),
                    );
                } else if let Some(media) = &entry.media {
                    item = item.push(text(&media.name));
                }
                if !entry.files.is_empty() {
                    item = item.push(self.file_rows(
                        &entry.message,
                        &entry.files,
                        entry.own,
                        copy,
                        ready,
                        Surface::Catalog,
                    ));
                }
                entries = entries.push(item);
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
                                (can_page && page.number > 0).then_some(Message::Previous)
                            ),
                        text(format!("{} / {}", page.number + 1, page.pages)),
                        button(copy.next).style(appearance::quiet).on_press_maybe(
                            (can_page && page.number + 1 < page.pages).then_some(Message::Next)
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
            Surface::Chat,
        )
    }

    fn file_rows<'a>(
        &'a self,
        message: &MessageTarget,
        files: &'a [FileInfo],
        own: bool,
        copy: RoomFilesCopy,
        enabled: bool,
        surface: Surface,
    ) -> Element<'a, Message> {
        let mut rows = column![].spacing(5);
        for file in files {
            let target = FileTarget {
                message: message.clone(),
                file_id: file.id.clone(),
            };
            let inspect_target = target.clone();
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
                            | FileStatus::Revealed
                            | FileStatus::Failed {
                                operation: FileOperation::Verify,
                                ..
                            }
                    )
                );
            let preview = self
                .view_id
                .filter(|_| {
                    local && campfire_application::chat::room_files::supports_image(&file.name)
                })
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
            let active = status.is_some_and(active_transfer);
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
            let file_view = if let Some((session, source)) = preview {
                self.images.inline(
                    file_row.into(),
                    session,
                    surface,
                    source,
                    tracked
                        .filter(|file| file.status == FileStatus::Downloaded)
                        .map(|file| file.ticket),
                )
            } else {
                file_row.into()
            };
            let mut item = column![file_view].spacing(3);
            if let Some(label) = tracked
                .and_then(|file| file.details.as_ref())
                .map(|details| transfer_details_label(details, copy))
                .filter(|label| !label.is_empty())
            {
                item = item.push(text(label).size(12).color(appearance::MUTED));
            }
            if own {
                for upload in self
                    .uploads
                    .iter()
                    .filter(|upload| upload.file_id == file.id)
                {
                    let mut transfer = row![
                        text(format!("{} → {}", copy.upload, upload.recipient_name))
                            .size(12)
                            .width(Length::Fill),
                        text(transfer_status_label(upload.status, copy)).size(12),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center);
                    if upload.cancellable {
                        transfer = transfer.push(appearance::icon_button(
                            appearance::Icon::Close,
                            appearance::MUTED,
                            copy.cancel,
                            enabled.then_some(Message::CancelUpload(
                                upload.file_id.clone(),
                                upload.recipient.clone(),
                            )),
                        ));
                    }
                    item = item.push(transfer);
                    let details = transfer_details_label(&upload.details, copy);
                    if !details.is_empty() {
                        item = item.push(text(details).size(12).color(appearance::MUTED));
                    }
                }
            }
            rows = if let Some(view) = self.view_id.filter(|_| !own) {
                rows.push(
                    sensor(item)
                        .key((
                            view,
                            surface as usize,
                            inspect_target.clone(),
                            file.sha256.clone(),
                        ))
                        .on_hide(Message::Inspect(
                            view,
                            inspect_target.clone(),
                            surface,
                            false,
                        ))
                        .on_show(move |_| {
                            Message::Inspect(view, inspect_target.clone(), surface, true)
                        }),
                )
            } else {
                rows.push(item)
            };
        }
        rows.into()
    }
}

fn active_transfer(status: FileStatus) -> bool {
    matches!(
        status,
        FileStatus::Queued | FileStatus::Downloading { .. } | FileStatus::Saving
    )
}

fn retry_lookup(error: FileError) -> Option<Instant> {
    matches!(
        error,
        FileError::Busy | FileError::Queue(campfire_application::session::QueueUnavailable::Full)
    )
    .then(|| Instant::now() + Duration::from_secs(1))
}

fn transfer_status_label(status: FileStatus, copy: RoomFilesCopy) -> String {
    match status {
        FileStatus::Downloading { received, total } => {
            format!("{} / {}", size(received), size(total))
        }
        FileStatus::Queued => copy.queued.into(),
        FileStatus::Saving => copy.saving.into(),
        FileStatus::Downloaded | FileStatus::Verified | FileStatus::Revealed => {
            copy.complete.into()
        }
        FileStatus::Cancelled => copy.cancelled.into(),
        FileStatus::Failed { error, .. } => (copy.error)(&error),
        FileStatus::Missing => String::new(),
    }
}

fn transfer_details_label(details: &TransferDetails, copy: RoomFilesCopy) -> String {
    let mut parts = Vec::new();
    if details.bytes_per_second > 0 {
        parts.push((copy.per_second)(&size(details.bytes_per_second)));
    }
    if details.resumed_bytes > 0 {
        parts.push((copy.resumed)(&size(details.resumed_bytes)));
    }
    if let Some(error) = &details.error {
        parts.push(error.clone());
    }
    parts.join(" · ")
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

    fn file_target(id: &str) -> FileTarget {
        FileTarget {
            message: MessageTarget {
                author_id: "peer".into(),
                message_id: "message".into(),
            },
            file_id: id.into(),
        }
    }

    #[test]
    fn background_lookup_retries_backpressure_without_a_banner_or_stale_session() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let target = file_target("downloaded-zip");
        let request = state
            .update(Message::Inspect(
                state.view_id.unwrap(),
                target.clone(),
                Surface::Chat,
                true,
            ))
            .unwrap();
        state.apply(FileEvent {
            destination: request.destination.clone(),
            ticket: request.ticket,
            update: FileUpdate::File {
                target: target.clone(),
                status: FileStatus::Failed {
                    operation: FileOperation::Locate,
                    error: FileError::Busy,
                },
            },
        });
        assert!(state.error().is_none());
        assert!(state.needs_poll());
        assert!(state.poll().is_none());
        state
            .transfers
            .get_mut(&target.file_id)
            .unwrap()
            .retry_after = Some(Instant::now());
        let retry = state.poll().unwrap();
        assert_eq!(retry.ticket, request.ticket);
        assert!(matches!(
            retry.action,
            FileAction::File {
                operation: FileOperation::Locate,
                ..
            }
        ));
        state.reject(
            retry.ticket,
            FileError::Queue(campfire_application::session::QueueUnavailable::Full),
        );
        assert!(state.needs_poll());
        assert!(state.error().is_none());
        state.set_destination(Some(destination(TextChannel::General)));
        assert!(!state.needs_poll());
        assert!(state.poll().is_none());
    }

    #[test]
    fn visible_files_restore_local_state_and_ignore_previous_room_results() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let view = state.view_id.unwrap();
        let target = file_target("downloaded-zip");
        let request = state
            .update(Message::Inspect(view, target.clone(), Surface::Chat, true))
            .unwrap();
        assert!(matches!(
            request.action,
            FileAction::File {
                operation: FileOperation::Locate,
                ..
            }
        ));
        assert!(
            state
                .update(Message::Inspect(view, target.clone(), Surface::Chat, true))
                .is_none()
        );
        state.apply(FileEvent {
            destination: request.destination.clone(),
            ticket: request.ticket,
            update: FileUpdate::File {
                target: target.clone(),
                status: FileStatus::Downloaded,
            },
        });
        assert_eq!(
            state.transfers[&target.file_id].status,
            FileStatus::Downloaded
        );
        state.set_destination(Some(destination(TextChannel::General)));
        state.apply(FileEvent {
            destination: request.destination,
            ticket: request.ticket,
            update: FileUpdate::File {
                target: target.clone(),
                status: FileStatus::Downloaded,
            },
        });
        assert!(state.transfers.is_empty());
        assert!(
            state
                .update(Message::Inspect(view, target.clone(), Surface::Chat, true))
                .is_none()
        );
        assert!(
            state
                .update(Message::Inspect(
                    state.view_id.unwrap(),
                    target,
                    Surface::Chat,
                    true
                ))
                .is_some()
        );
    }

    #[test]
    fn catalog_filter_resets_page_and_preserves_query() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let first = state.update(Message::List).unwrap();
        state.apply(FileEvent {
            destination: first.destination,
            ticket: first.ticket,
            update: FileUpdate::Listed(Ok(FilePage {
                entries: vec![],
                number: 2,
                pages: 4,
            })),
        });
        state.update(Message::Query("кот".into()));
        let filtered = state.update(Message::Filter(FileFilter::Media)).unwrap();
        assert!(
            matches!(filtered.action, FileAction::List { query, page: 0, filter: FileFilter::Media } if query == "кот")
        );
    }

    #[test]
    fn locating_long_history_is_bounded_and_does_not_evict_a_download() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        state.update(Message::File(
            file_target("active"),
            FileOperation::Download,
        ));
        for index in 0..MAX_CACHED_FILES + 20 {
            state.update(Message::Inspect(
                state.view_id.unwrap(),
                file_target(&format!("file-{index}")),
                Surface::Chat,
                true,
            ));
        }
        assert_eq!(state.cache_order.len(), MAX_CACHED_FILES);
        assert_eq!(state.transfers.len(), MAX_CACHED_FILES + 1);
        assert_eq!(state.transfers["active"].operation, FileOperation::Download);
        assert!(!state.needs_poll());
    }

    #[test]
    fn deleted_attachments_cannot_return_from_an_inflight_catalog_page() {
        use campfire_application::chat::room_files::ArchivedFiles;
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let first = state.update(Message::List).unwrap();
        let entry = ArchivedFiles {
            message: file_target("file").message,
            author: "Peer".into(),
            channel: TextChannel::General,
            timestamp: 1,
            own: false,
            files: vec![],
            media: None,
            media_payload: None,
        };
        let mut other = entry.clone();
        other.message.author_id = "another".into();
        let page = FilePage {
            entries: vec![entry.clone(), other.clone()],
            number: 0,
            pages: 1,
        };
        let listed = |request: FileRequest| FileEvent {
            destination: request.destination,
            ticket: request.ticket,
            update: FileUpdate::Listed(Ok(page.clone())),
        };
        state.apply(listed(first));
        let refresh = state.update(Message::Find).unwrap();
        state.forget_message(entry.message.clone());
        let visible = |state: &State| {
            state
                .catalog
                .as_ref()
                .unwrap()
                .page
                .as_ref()
                .unwrap()
                .entries
                .clone()
        };
        assert_eq!(visible(&state), [other.clone()]);
        state.apply(listed(refresh));
        assert_eq!(visible(&state), [other]);
        assert!(
            state
                .catalog
                .as_ref()
                .unwrap()
                .deleted_while_reading
                .is_empty()
        );
    }

    #[test]
    fn deletion_reloads_the_applied_page_and_coalesces_late_deletions() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let listed = |request: FileRequest, number, pages| FileEvent {
            destination: request.destination,
            ticket: request.ticket,
            update: FileUpdate::Listed(Ok(FilePage {
                entries: vec![],
                number,
                pages,
            })),
        };
        let first = state.update(Message::List).unwrap();
        state.apply(listed(first, 0, 3));
        state.update(Message::Query("zip".into()));
        let files = state.update(Message::Filter(FileFilter::Files)).unwrap();
        state.apply(listed(files, 0, 3));
        let next = state.update(Message::Next).unwrap();
        state.apply(listed(next, 1, 3));
        state.update(Message::Query("draft".into()));
        let deleted = file_target("file").message;
        state.forget_message(deleted.clone());
        assert!(state.needs_poll());
        assert!(state.update(Message::Next).is_none());
        let refresh = state.poll().unwrap();
        assert!(
            matches!(&refresh.action, FileAction::List { query, page: 1, filter: FileFilter::Files } if query == "zip")
        );
        state.forget_message(deleted.clone());
        assert!(state.poll().is_none());
        state.apply(listed(refresh, 1, 3));
        let retry = state.poll().unwrap();
        state.apply(listed(retry, 1, 2));
        assert!(!state.needs_poll());
        assert!(state.update(Message::Next).is_none());
        state.forget_message(deleted);
        let failed = state.poll().unwrap();
        state.reject(failed.ticket, FileError::Busy);
        assert!(!state.needs_poll());
        assert!(state.update(Message::Previous).is_none());
        let images = state.update(Message::Filter(FileFilter::Images)).unwrap();
        state.apply(FileEvent {
            destination: images.destination,
            ticket: images.ticket,
            update: FileUpdate::Listed(Err(FileError::ReadHistory)),
        });
        assert!(!state.needs_poll());
        let find = state.update(Message::Find).unwrap();
        assert!(
            matches!(find.action, FileAction::List { query, page: 0, filter: FileFilter::Files } if query == "draft")
        );
    }

    #[test]
    fn automatic_downloads_release_old_progress_without_evicting_a_retry() {
        let mut state = State::default();
        let destination = destination(TextChannel::General);
        state.set_destination(Some(destination.clone()));
        let download = |state: &mut State, target: FileTarget| {
            let ticket = SessionId::unique();
            for update in [
                FileUpdate::Automatic {
                    target: target.clone(),
                },
                FileUpdate::File {
                    target,
                    status: FileStatus::Downloaded,
                },
            ] {
                state.apply(FileEvent {
                    destination: destination.clone(),
                    ticket,
                    update,
                });
            }
        };
        let retried = file_target("retried");
        download(&mut state, retried.clone());
        let restart = state
            .update(Message::File(retried, FileOperation::Download))
            .unwrap();
        let view = state.view_id.unwrap();
        let zip = file_target("visible-zip");
        state.update(Message::Inspect(view, zip.clone(), Surface::Chat, true));
        let request = state
            .update(Message::File(zip.clone(), FileOperation::Download))
            .unwrap();
        state.apply(FileEvent {
            destination: destination.clone(),
            ticket: request.ticket,
            update: FileUpdate::File {
                target: zip.clone(),
                status: FileStatus::Downloaded,
            },
        });
        for index in 0..MAX_CACHED_FILES + 30 {
            download(&mut state, file_target(&format!("download-{index}")));
        }
        assert_eq!(state.transfers.len(), MAX_CACHED_FILES + 1);
        assert_eq!(state.transfers["retried"].ticket, restart.ticket);
        assert_eq!(state.transfers["retried"].status, FileStatus::Queued);
        assert!(!state.transfers.contains_key("download-0"));
        assert_eq!(state.transfers[&zip.file_id].status, FileStatus::Downloaded);
        state.update(Message::Inspect(view, zip.clone(), Surface::Chat, false));
        download(&mut state, file_target("new"));
        assert!(!state.transfers.contains_key(&zip.file_id));
        assert!(!state.needs_poll());
    }

    #[test]
    fn cancelling_an_upload_addresses_only_that_file_and_recipient() {
        let mut state = State::default();
        state.set_destination(Some(destination(TextChannel::General)));
        let request = state
            .update(Message::CancelUpload("file-a".into(), "peer-b".into()))
            .unwrap();
        assert!(
            matches!(request.action, FileAction::CancelUpload { file_id, recipient } if file_id == "file-a" && recipient == "peer-b")
        );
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
        assert!(state.accepts_drop());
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
        assert!(!state.accepts_drop());
        state.update(Message::Dropped(
            std::env::temp_dir().join("drop-behind-picker"),
        ));
        assert!(!state.dialog_open());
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
