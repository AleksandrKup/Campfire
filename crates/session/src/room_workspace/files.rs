//! Desktop adapter for the attachment picker, archive, and room file transfers.
mod automatic_images;
use campfire_networking::{files, history::RoomArchive, room::Command};

use super::{Controller, Output, Session};
use crate::chat::{ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, attachments::Attachment};
use campfire_application::{
    chat::{
        attachment_offer::{AttachmentOffer, AttachmentOutbox},
        attachment_storage::LocalCopies,
        room_actions::MessageTarget,
        room_files::{
            ArchivedFiles, Destination, FileAction, FileError, FileEvent, FileOperation, FilePage,
            FileRequest, FileStatus, FileTarget, FileUpdate, MAX_ATTACHMENTS,
        },
    },
    room::RoomEvent,
    session::{QueueUnavailable, SessionId},
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

const FILE_PAGE_SIZE: usize = 20;
const MAX_ACTIVE_TRANSFERS: usize = 16;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct FileJobs {
    picker: Option<PendingJob>,
    archive: Option<PendingJob>,
    reveal: Option<PendingJob>,
}

struct PendingJob {
    destination: Destination,
    ticket: SessionId,
    receiver: Receiver<FileUpdate>,
    worker_failed: FileUpdate,
}

impl PendingJob {
    fn start(
        destination: Destination,
        ticket: SessionId,
        failure: FileUpdate,
        worker: impl FnOnce() -> FileUpdate + Send + 'static,
    ) -> Result<Self, FileUpdate> {
        let (sender, receiver) = mpsc::sync_channel(1);
        if std::thread::Builder::new()
            .name("campfire-room-file-job".into())
            .spawn(move || {
                let _ = sender.send(worker());
            })
            .is_err()
        {
            return Err(failure);
        }
        Ok(Self {
            destination,
            ticket,
            receiver,
            worker_failed: failure,
        })
    }

    fn poll(job: &mut Option<Self>, output: &Output<RoomEvent>) {
        let Some(pending) = job.as_ref() else {
            return;
        };
        let result = match pending.receiver.try_recv() {
            Ok(update) => Some(update),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        if let Some(pending) = job.take() {
            send(
                output,
                pending.destination,
                pending.ticket,
                result.unwrap_or(pending.worker_failed),
            );
        }
    }
}

#[derive(Default)]
pub(super) struct Transfers {
    automatic: automatic_images::AutomaticImages,
    active: HashMap<String, ActiveFile>,
    last_poll: Option<Instant>,
    offer: Option<(Destination, SessionId)>,
}

struct ActiveFile {
    automatic: Option<automatic_images::Offer>,
    destination: Destination,
    ticket: SessionId,
    target: FileTarget,
    progress: Option<Arc<files::progress::TransferProgress>>,
    last_status: FileStatus,
    cancel_requested: bool,
}

impl ActiveFile {
    fn report(&self, output: &Output<RoomEvent>, status: FileStatus) {
        send(
            output,
            self.destination.clone(),
            self.ticket,
            FileUpdate::File {
                target: self.target.clone(),
                status,
            },
        );
    }
}

impl FileJobs {
    pub(super) fn picking_attachments(&self) -> bool {
        self.picker.is_some()
    }
}

impl Transfers {
    pub(super) fn active_downloads(&self) -> usize {
        self.active
            .values()
            .filter(|file| {
                file.progress
                    .as_ref()
                    .is_some_and(|progress| progress.snapshot().phase.active())
            })
            .count()
    }

    pub(super) fn busy_for_update(&self) -> bool {
        self.offer.is_some() || !self.active.is_empty()
    }
    pub(super) fn offer_finished(&mut self, success: bool, output: &Output<RoomEvent>) {
        if let Some((destination, ticket)) = self.offer.take() {
            let result = if success {
                Ok(())
            } else {
                Err(FileError::Prepare)
            };
            send(output, destination, ticket, FileUpdate::Sent(result));
        }
    }

    pub(super) fn started(&mut self, id: &str, progress: Arc<files::progress::TransferProgress>) {
        if let Some(file) = self.active.get_mut(id) {
            if file.cancel_requested {
                progress.cancel();
            }
            file.progress = Some(progress);
        }
    }

    pub(super) fn saved(&mut self, id: &str, output: &Output<RoomEvent>) {
        if let Some(file) = self.active.remove(id) {
            file.report(output, FileStatus::Downloaded);
        }
    }

    pub(super) fn verified(&mut self, id: &str, success: bool, output: &Output<RoomEvent>) {
        if let Some(file) = self.active.remove(id) {
            let status = if success {
                FileStatus::Verified
            } else {
                failed(FileOperation::Verify, FileError::Verify)
            };
            file.report(output, status);
        }
    }

    pub(super) fn poll(&mut self, output: &Output<RoomEvent>) {
        use files::progress::TransferPhase;

        if self.active.is_empty()
            || self
                .last_poll
                .is_some_and(|time| time.elapsed() < PROGRESS_INTERVAL)
        {
            return;
        }
        self.last_poll = Some(Instant::now());
        self.active.retain(|_, file| {
            let Some(progress) = &file.progress else {
                return true;
            };
            let snapshot = progress.snapshot();
            let status = match snapshot.phase {
                TransferPhase::Waiting => FileStatus::Queued,
                TransferPhase::Receiving => FileStatus::Downloading {
                    received: snapshot.transferred,
                    total: snapshot.total,
                },
                TransferPhase::Saving => FileStatus::Saving,
                TransferPhase::Complete => FileStatus::Downloaded,
                TransferPhase::Cancelled => FileStatus::Cancelled,
                TransferPhase::Failed(_) => failed(FileOperation::Download, FileError::Download),
                TransferPhase::Sending | TransferPhase::Confirming => return true,
            };
            if file.last_status != status {
                file.report(output, status);
                file.last_status = status;
            }
            if matches!(status, FileStatus::Failed { .. })
                && !file.cancel_requested
                && let Some(offer) = file.automatic.take()
            {
                self.automatic.retry(offer);
            }
            !matches!(
                status,
                FileStatus::Downloaded | FileStatus::Cancelled | FileStatus::Failed { .. }
            )
        });
    }
}

impl Controller {
    pub(super) fn apply_file_request(&mut self, request: FileRequest) {
        let FileRequest {
            destination,
            ticket,
            action,
        } = request;
        let restarting = self.updates.installing();
        let Some(session) = self.room.as_mut().filter(|session| {
            !restarting
                && session.connection.identity() == destination.session_id
                && session
                    .room
                    .as_ref()
                    .is_some_and(|room| room.id == destination.room_id)
        }) else {
            let error = if restarting {
                FileError::Busy
            } else {
                FileError::DestinationChanged
            };
            let update = match action {
                FileAction::Pick => FileUpdate::Picked(Err(error)),
                FileAction::PasteImage => FileUpdate::Pasted(Err(error)),
                FileAction::Send { .. } => FileUpdate::Sent(Err(error)),
                FileAction::List { .. } => FileUpdate::Listed(Err(error)),
                FileAction::File { target, operation } => FileUpdate::File {
                    target,
                    status: failed(operation, error),
                },
            };
            send(&self.output, destination, ticket, update);
            return;
        };

        let update = match action {
            FileAction::Pick => {
                if self.file_jobs.picker.is_some() {
                    FileUpdate::Picked(Err(FileError::Busy))
                } else {
                    let ui = self.ui.clone();
                    let labels = self.copy.dialog_labels();
                    match PendingJob::start(
                        destination.clone(),
                        ticket,
                        FileUpdate::Picked(Err(FileError::OpenPicker)),
                        move || FileUpdate::Picked(Ok(ui.pick_attachments(labels.attachments))),
                    ) {
                        Ok(job) => {
                            self.file_jobs.picker = Some(job);
                            return;
                        }
                        Err(error) => error,
                    }
                }
            }
            FileAction::PasteImage => {
                if self.file_jobs.picker.is_some() {
                    FileUpdate::Pasted(Err(FileError::Busy))
                } else {
                    let ui = self.ui.clone();
                    match PendingJob::start(
                        destination.clone(),
                        ticket,
                        FileUpdate::Pasted(Err(FileError::Clipboard(
                            campfire_application::desktop::ClipboardImageError::Unavailable,
                        ))),
                        move || {
                            FileUpdate::Pasted(ui.clipboard_image().map_err(FileError::Clipboard))
                        },
                    ) {
                        Ok(job) => {
                            self.file_jobs.picker = Some(job);
                            return;
                        }
                        Err(error) => error,
                    }
                }
            }
            FileAction::Send {
                paths,
                clipboard_images,
                caption,
            } => {
                if session.transfers.offer.is_some() {
                    FileUpdate::Sent(Err(FileError::Busy))
                } else {
                    match session.offer_files(destination.channel, paths, clipboard_images, caption)
                    {
                        Ok(()) => {
                            session.transfers.offer = Some((destination, ticket));
                            return;
                        }
                        Err(error) => FileUpdate::Sent(Err(error)),
                    }
                }
            }
            FileAction::List { query, page } => {
                if self.file_jobs.archive.is_some() {
                    FileUpdate::Listed(Err(FileError::Busy))
                } else {
                    let history = self.history.clone();
                    let room = destination.room_id.clone();
                    let own = session.own_id.clone();
                    match PendingJob::start(
                        destination.clone(),
                        ticket,
                        FileUpdate::Listed(Err(FileError::ReadHistory)),
                        move || {
                            FileUpdate::Listed(archive_page(
                                history.as_ref(),
                                &room,
                                &own,
                                &query,
                                page,
                            ))
                        },
                    ) {
                        Ok(job) => {
                            self.file_jobs.archive = Some(job);
                            return;
                        }
                        Err(error) => error,
                    }
                }
            }
            FileAction::File {
                target,
                operation: FileOperation::Reveal,
            } => {
                let path = if self.file_jobs.reveal.is_some() {
                    Err(FileError::Busy)
                } else {
                    session
                        .locate_attachment(
                            &self.attachment_files,
                            self.history.as_ref(),
                            &destination.room_id,
                            &target,
                        )
                        .and_then(|(_, path, _)| path.ok_or(FileError::FileUnavailable))
                };
                match path {
                    Err(error) => FileUpdate::File {
                        target,
                        status: failed(FileOperation::Reveal, error),
                    },
                    Ok(path) => {
                        let fallback = FileUpdate::File {
                            target: target.clone(),
                            status: failed(FileOperation::Reveal, FileError::Reveal),
                        };
                        match PendingJob::start(destination.clone(), ticket, fallback, move || {
                            let status = if reveal(&path).is_ok() {
                                FileStatus::Revealed
                            } else {
                                failed(FileOperation::Reveal, FileError::Reveal)
                            };
                            FileUpdate::File { target, status }
                        }) {
                            Ok(job) => {
                                self.file_jobs.reveal = Some(job);
                                return;
                            }
                            Err(error) => error,
                        }
                    }
                }
            }
            FileAction::File { target, operation } => {
                let status = session
                    .file_operation(
                        &self.attachment_files,
                        self.history.as_ref(),
                        &destination,
                        ticket,
                        &target,
                        operation,
                    )
                    .unwrap_or_else(|error| failed(operation, error));
                FileUpdate::File { target, status }
            }
        };
        send(&self.output, destination, ticket, update);
    }

    pub(super) fn poll_file_jobs(&mut self) {
        PendingJob::poll(&mut self.file_jobs.picker, &self.output);
        PendingJob::poll(&mut self.file_jobs.archive, &self.output);
        PendingJob::poll(&mut self.file_jobs.reveal, &self.output);
    }
}

impl Session {
    fn offer_files(
        &self,
        channel: campfire_application::room::TextChannel,
        paths: Vec<PathBuf>,
        clipboard_images: Vec<Arc<[u8]>>,
        mut caption: String,
    ) -> Result<(), FileError> {
        if (paths.is_empty() && clipboard_images.is_empty())
            || paths.iter().any(|path| !path.is_absolute())
        {
            return Err(FileError::NoFiles);
        }
        if paths.len().saturating_add(clipboard_images.len()) > MAX_ATTACHMENTS {
            return Err(FileError::TooManyFiles);
        }
        caption.truncate(caption.trim_end().len());
        if caption.len() > MAX_CHAT_MESSAGE_BYTES {
            return Err(FileError::CaptionTooLong);
        }
        self.connection
            .try_offer(AttachmentOffer {
                paths,
                caption,
                channel,
                clipboard_images,
            })
            .map_err(|_| FileError::Queue(QueueUnavailable::Full))
    }

    fn file_operation(
        &mut self,
        attachment_files: &impl LocalCopies,
        history: &dyn RoomArchive,
        destination: &Destination,
        ticket: SessionId,
        target: &FileTarget,
        operation: FileOperation,
    ) -> Result<FileStatus, FileError> {
        if operation == FileOperation::Cancel {
            let file = self
                .transfers
                .active
                .get_mut(&target.file_id)
                .filter(|file| &file.target == target)
                .ok_or(FileError::FileUnavailable)?;
            file.cancel_requested = true;
            if let Some(progress) = &file.progress {
                progress.cancel();
            }
            return Ok(file.last_status);
        }
        // A click may race the automatic offer for this very file. Hand progress
        // to the explicit request and continue the already running download.
        if operation == FileOperation::Download
            && let Some(file) = self.transfers.active.get_mut(&target.file_id)
            && file.target == *target
            && file.automatic.is_some()
            && !file.cancel_requested
        {
            file.automatic = None;
            file.ticket = ticket;
            return Ok(file.last_status);
        }
        if self.transfers.active.contains_key(&target.file_id)
            || self.transfers.active.len() >= MAX_ACTIVE_TRANSFERS
        {
            return Err(FileError::Busy);
        }
        let (attachment, local, own) =
            self.locate_attachment(attachment_files, history, &destination.room_id, target)?;
        let command = match operation {
            FileOperation::Download if local.is_some() => return Ok(FileStatus::Downloaded),
            FileOperation::Download if own => return Err(FileError::FileUnavailable),
            FileOperation::Download => Command::Download {
                peer: target.message.author_id.clone(),
                attachment,
            },
            FileOperation::Verify if !own && local.is_some() => Command::VerifyFile(attachment),
            FileOperation::Verify | FileOperation::Cancel | FileOperation::Reveal => {
                return Err(FileError::FileUnavailable);
            }
        };
        self.connection
            .commands()
            .try_send(command)
            .map_err(FileError::Queue)?;
        self.transfers.automatic.forget(&target.file_id);
        self.transfers.active.insert(
            target.file_id.clone(),
            ActiveFile {
                automatic: None,
                destination: destination.clone(),
                ticket,
                target: target.clone(),
                progress: None,
                last_status: FileStatus::Queued,
                cancel_requested: false,
            },
        );
        Ok(FileStatus::Queued)
    }

    fn locate_attachment(
        &self,
        attachment_files: &impl LocalCopies,
        history: &dyn RoomArchive,
        room_id: &str,
        target: &FileTarget,
    ) -> Result<(Attachment, Option<PathBuf>, bool), FileError> {
        let message_key =
            MessageKey::from_parts(&target.message.author_id, &target.message.message_id);
        let row = self
            .index
            .row(&message_key)
            .filter(|row| !row.deleted)
            .ok_or(FileError::FileUnavailable)?;
        let records = history
            .timeline_rows(room_id, std::slice::from_ref(row))
            .map_err(|_| FileError::ReadHistory)?;
        let attachment = records
            .iter()
            .find(|record| message_key.matches(&record.message) && !record.message.is_deleted())
            .and_then(|record| {
                record
                    .message
                    .files()
                    .find(|file| file.id == target.file_id)
            })
            .ok_or(FileError::FileUnavailable)?;
        let own = target.message.author_id == self.own_id;
        let local = if own {
            attachment_files.existing_outgoing(attachment)
        } else {
            attachment_files.existing_download(attachment)
        };
        Ok((attachment.clone(), local, own))
    }
}

fn failed(operation: FileOperation, error: FileError) -> FileStatus {
    FileStatus::Failed { operation, error }
}

fn send(
    output: &Output<RoomEvent>,
    destination: Destination,
    ticket: SessionId,
    update: FileUpdate,
) {
    output.send(RoomEvent::Files(FileEvent {
        destination,
        ticket,
        update,
    }));
}

pub(super) fn reveal(path: &Path) -> std::io::Result<()> {
    let parent = path.parent().ok_or(std::io::ErrorKind::NotFound)?;
    campfire_infrastructure::platform_files::open_directory(parent)
}

fn archive_page(
    history: &dyn RoomArchive,
    room: &str,
    own_id: &str,
    query: &str,
    number: usize,
) -> Result<FilePage, FileError> {
    let query = query.to_lowercase();
    let terms: Vec<_> = query.split_whitespace().collect();
    let matches = |message: &ChatMessage| {
        if message.is_deleted() || !message.has_files() {
            return false;
        }
        if terms.is_empty() {
            return true;
        }
        let author = message.name.to_lowercase();
        let filenames = message.file_names().to_lowercase();
        terms
            .iter()
            .all(|term| author.contains(term) || filenames.contains(term))
    };
    let mut tail = VecDeque::with_capacity(FILE_PAGE_SIZE);
    let mut total = 0usize;
    history
        .visit(room, &mut |record| {
            if matches(&record.message) {
                total += 1;
                if number == 0 {
                    if tail.len() == FILE_PAGE_SIZE {
                        tail.pop_front();
                    }
                    tail.push_back(record.message);
                }
            }
        })
        .map_err(|_| FileError::ReadHistory)?;
    let pages = total.div_ceil(FILE_PAGE_SIZE).max(1);
    let number = number.min(pages - 1);
    if number > 0 || (number == 0 && total > 0 && tail.is_empty()) {
        let end = total.saturating_sub(number.saturating_mul(FILE_PAGE_SIZE));
        let start = end.saturating_sub(FILE_PAGE_SIZE);
        let mut ordinal = 0;
        history
            .visit(room, &mut |record| {
                if matches(&record.message) {
                    if (start..end).contains(&ordinal) {
                        tail.push_back(record.message);
                    }
                    ordinal += 1;
                }
            })
            .map_err(|_| FileError::ReadHistory)?;
    }
    let entries = tail
        .into_iter()
        .rev()
        .map(|message| ArchivedFiles {
            files: message.files().cloned().collect(),
            own: message.author == own_id,
            author: message.name,
            message: MessageTarget {
                author_id: message.author,
                message_id: message.id,
            },
        })
        .collect();
    Ok(FilePage {
        entries,
        number,
        pages,
    })
}
