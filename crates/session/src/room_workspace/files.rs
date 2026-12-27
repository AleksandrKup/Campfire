//! Desktop adapter for the attachment picker, archive, and room file transfers.
mod automatic_images;
use campfire_networking::{files, history::RoomArchive, room::Command};

use super::{Controller, HistoryService, Output, Session};
use crate::chat::{ChatMessage, MAX_CHAT_MESSAGE_BYTES, MessageKey, attachments::Attachment};
use campfire_application::{
    chat::{
        attachment_offer::{AttachmentOffer, AttachmentOutbox},
        attachment_storage::LocalCopies,
        room_actions::MessageTarget,
        room_files::{
            ArchivedFiles, Destination, FileAction, FileError, FileEvent, FileFilter,
            FileOperation, FilePage, FileRequest, FileStatus, FileTarget, FileUpdate,
            MAX_ATTACHMENTS, OutgoingFile, TransferDetails, supports_image,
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
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    time::{Duration, Instant},
};

const FILE_PAGE_SIZE: usize = 20;
const MAX_ACTIVE_TRANSFERS: usize = 16;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const MAX_LOCATE_JOBS: usize = 32;

#[derive(Default)]
pub(super) struct FileJobs {
    picker: Option<PendingJob>,
    archive: Option<PendingJob>,
    reveal: Option<PendingJob>,
    locator: Option<Locator>,
}

#[derive(Clone)]
struct LocateRequest {
    destination: Destination,
    ticket: SessionId,
    target: FileTarget,
    row: campfire_infrastructure::history::rooms::Row,
    own: bool,
    cancelled: Arc<AtomicBool>,
}

struct LocateResult {
    request: LocateRequest,
    status: FileStatus,
}

/// One reusable disk worker, with a bound on queued, executing and completed
/// requests together. A slow portable drive never blocks the room worker.
struct Locator {
    requests: SyncSender<LocateRequest>,
    results: Receiver<LocateResult>,
    pending: Vec<LocateRequest>,
    running: bool,
}

impl Locator {
    fn start(
        mut locate: impl FnMut(&LocateRequest) -> FileStatus + Send + 'static,
    ) -> std::io::Result<Self> {
        let (requests, receive) = mpsc::sync_channel::<LocateRequest>(MAX_LOCATE_JOBS);
        let (send, results) = mpsc::sync_channel(MAX_LOCATE_JOBS);
        std::thread::Builder::new()
            .name("campfire-file-locator".into())
            .spawn(move || {
                while let Ok(request) = receive.recv() {
                    let status = if request.cancelled.load(Ordering::Acquire) {
                        failed(FileOperation::Locate, FileError::DestinationChanged)
                    } else {
                        locate(&request)
                    };
                    if send.send(LocateResult { request, status }).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests,
            results,
            pending: Vec::new(),
            running: true,
        })
    }

    fn enqueue(&mut self, request: LocateRequest) -> Result<(), FileError> {
        if self.pending.len() >= MAX_LOCATE_JOBS {
            return Err(FileError::Busy);
        }
        match self.requests.try_send(request.clone()) {
            Ok(()) => {
                self.pending.push(request);
                Ok(())
            }
            Err(TrySendError::Full(_)) => Err(FileError::Busy),
            Err(TrySendError::Disconnected(_)) => Err(FileError::ReadHistory),
        }
    }

    fn poll(&mut self, current: impl Fn(&LocateRequest) -> bool) -> Vec<LocateResult> {
        for request in &self.pending {
            if !current(request) {
                request.cancelled.store(true, Ordering::Release);
            }
        }
        let mut completed = Vec::new();
        loop {
            let result = match self.results.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.running = false;
                    completed.extend(
                        self.pending
                            .drain(..)
                            .filter(|request| current(request))
                            .map(|request| LocateResult {
                                request,
                                status: failed(FileOperation::Locate, FileError::ReadHistory),
                            }),
                    );
                    break;
                }
            };
            self.pending
                .retain(|request| request.ticket != result.request.ticket);
            if current(&result.request) {
                completed.push(result);
            }
        }
        completed
    }
}

impl Drop for Locator {
    fn drop(&mut self) {
        for request in &self.pending {
            request.cancelled.store(true, Ordering::Release);
        }
    }
}

fn locate_file(
    request: &LocateRequest,
    history: &HistoryService,
    files: &impl LocalCopies,
) -> FileStatus {
    let result = (|| {
        let records = history
            .timeline_rows(
                &request.destination.room_id,
                std::slice::from_ref(&request.row),
            )
            .map_err(|_| FileError::ReadHistory)?;
        let attachment = records
            .iter()
            .find(|record| request.row.key.matches(&record.message) && !record.message.is_deleted())
            .and_then(|record| {
                record
                    .message
                    .files()
                    .find(|file| file.id == request.target.file_id)
            })
            .ok_or(FileError::FileUnavailable)?;
        let local = if request.own {
            files.existing_outgoing(attachment)
        } else {
            files.existing_download(attachment)
        };
        Ok(if local.is_some() {
            FileStatus::Downloaded
        } else {
            FileStatus::Missing
        })
    })();
    result.unwrap_or_else(|error| failed(FileOperation::Locate, error))
}

fn locate_is_current(session: Option<&Session>, request: &LocateRequest) -> bool {
    session.is_some_and(|session| {
        session.connection.identity() == request.destination.session_id
            && session
                .room
                .as_ref()
                .is_some_and(|room| room.id == request.destination.room_id)
    })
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
    last_upload_poll: Option<Instant>,
    uploads: Vec<OutgoingFile>,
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

    fn locate(
        &mut self,
        request: LocateRequest,
        history: HistoryService,
        files: campfire_infrastructure::attachments::LocalAttachments,
    ) -> Result<(), FileError> {
        if self.locator.as_ref().is_none_or(|locator| !locator.running) {
            self.locator = Some(
                Locator::start(move |request| locate_file(request, &history, &files))
                    .map_err(|_| FileError::ReadHistory)?,
            );
        }
        self.locator
            .as_mut()
            .expect("created locator")
            .enqueue(request)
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
            send(
                output,
                file.destination.clone(),
                file.ticket,
                FileUpdate::Transfer {
                    target: file.target.clone(),
                    details: transfer_details(&snapshot),
                },
            );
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
                FileAction::CancelUpload { .. } => FileUpdate::Uploads(Vec::new()),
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
                if self.history.write_state()
                    == campfire_application::history::HistoryWriteState::Full
                {
                    FileUpdate::Sent(Err(FileError::Queue(QueueUnavailable::Full)))
                } else if session.transfers.offer.is_some() {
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
            FileAction::CancelUpload { file_id, recipient } => {
                session.connection.cancel_upload(&file_id, &recipient);
                session.transfers.last_upload_poll = None;
                return;
            }
            FileAction::List {
                query,
                page,
                filter,
            } => {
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
                                filter,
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
                operation: FileOperation::Locate,
            } => {
                let key =
                    MessageKey::from_parts(&target.message.author_id, &target.message.message_id);
                let result = session
                    .index
                    .row(&key)
                    .filter(|row| !row.deleted)
                    .cloned()
                    .ok_or(FileError::FileUnavailable)
                    .and_then(|row| {
                        self.file_jobs.locate(
                            LocateRequest {
                                destination: destination.clone(),
                                ticket,
                                row,
                                own: target.message.author_id == session.own_id,
                                target: target.clone(),
                                cancelled: Arc::new(AtomicBool::new(false)),
                            },
                            self.history.clone(),
                            self.attachment_files.clone(),
                        )
                    });
                match result {
                    Ok(()) => return,
                    Err(error) => FileUpdate::File {
                        target,
                        status: failed(FileOperation::Locate, error),
                    },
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
        if let Some(locator) = &mut self.file_jobs.locator {
            let session = self.room.as_ref();
            for mut result in locator.poll(|request| locate_is_current(session, request)) {
                result.status =
                    match session.and_then(|session| session.index.row(&result.request.row.key)) {
                        Some(row)
                            if !row.deleted
                                && row.offset == result.request.row.offset
                                && row.received_at == result.request.row.received_at =>
                        {
                            result.status
                        }
                        Some(row) if !row.deleted => failed(FileOperation::Locate, FileError::Busy),
                        _ => failed(FileOperation::Locate, FileError::FileUnavailable),
                    };
                send(
                    &self.output,
                    result.request.destination,
                    result.request.ticket,
                    FileUpdate::File {
                        target: result.request.target,
                        status: result.status,
                    },
                );
            }
        }
        if let Some(session) = self.room.as_mut()
            && let Some(room) = &session.room
            && session
                .transfers
                .last_upload_poll
                .is_none_or(|last| last.elapsed() >= PROGRESS_INTERVAL)
        {
            session.transfers.last_upload_poll = Some(Instant::now());
            let uploads: Vec<_> = session
                .connection
                .uploads()
                .into_iter()
                .map(|upload| {
                    let recipient_name = session
                        .members
                        .iter()
                        .find(|member| member.address.id.to_string() == upload.recipient)
                        .map(|member| member.name.clone())
                        .unwrap_or_else(|| upload.recipient.chars().take(12).collect());
                    OutgoingFile {
                        file_id: upload.attachment_id,
                        name: upload.name,
                        recipient: upload.recipient,
                        recipient_name,
                        status: outgoing_status(&upload.progress),
                        details: transfer_details(&upload.progress),
                        cancellable: upload.progress.phase.cancellable(),
                    }
                })
                .collect();
            if uploads != session.transfers.uploads {
                session.transfers.uploads.clone_from(&uploads);
                send(
                    &self.output,
                    Destination {
                        room_id: room.id.clone(),
                        session_id: session.connection.identity(),
                        channel: Default::default(),
                    },
                    session.connection.identity(),
                    FileUpdate::Uploads(uploads),
                );
            }
        }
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
            FileOperation::Locate
            | FileOperation::Verify
            | FileOperation::Cancel
            | FileOperation::Reveal => {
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
    filter: FileFilter,
) -> Result<FilePage, FileError> {
    let query = query.to_lowercase();
    let terms: Vec<_> = query.split_whitespace().collect();
    let matches = |message: &ChatMessage| {
        if !catalog_accepts(message, filter) {
            return false;
        }
        if terms.is_empty() {
            return true;
        }
        let author = message.name.to_lowercase();
        let filenames = message.file_names().to_lowercase();
        let media = message
            .media
            .as_ref()
            .map(|media| media.name().to_lowercase())
            .unwrap_or_default();
        terms
            .iter()
            .all(|term| author.contains(term) || filenames.contains(term) || media.contains(term))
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
            timestamp: message.timestamp,
            channel: message.channel,
            media: message.media.as_ref().map(Into::into),
            media_payload: message.media.clone().map(Arc::new),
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

fn catalog_accepts(message: &ChatMessage, filter: FileFilter) -> bool {
    !message.is_deleted()
        && match filter {
            FileFilter::All => message.has_files() || message.media.is_some(),
            FileFilter::Files => message.has_files(),
            FileFilter::Images => message.files().any(|file| supports_image(&file.name)),
            FileFilter::Media => message.media.is_some(),
        }
}

fn transfer_details(snapshot: &files::progress::TransferSnapshot) -> TransferDetails {
    TransferDetails {
        bytes_per_second: snapshot.bytes_per_second.max(0.0).round() as u64,
        resumed_bytes: snapshot.resumed,
        error: match &snapshot.phase {
            files::progress::TransferPhase::Failed(error) => {
                Some(error.chars().take(512).collect())
            }
            _ => None,
        },
    }
}

fn outgoing_status(snapshot: &files::progress::TransferSnapshot) -> FileStatus {
    use files::progress::TransferPhase;
    match snapshot.phase {
        TransferPhase::Waiting => FileStatus::Queued,
        TransferPhase::Receiving | TransferPhase::Sending => FileStatus::Downloading {
            received: snapshot.transferred,
            total: snapshot.total,
        },
        TransferPhase::Saving | TransferPhase::Confirming => FileStatus::Saving,
        TransferPhase::Complete => FileStatus::Downloaded,
        TransferPhase::Cancelled => FileStatus::Cancelled,
        TransferPhase::Failed(_) => failed(FileOperation::Download, FileError::Download),
    }
}

#[cfg(feature = "test-support")]
pub(super) mod tests {
    use super::*;

    fn locate_request(session_id: SessionId, index: usize) -> LocateRequest {
        let target = FileTarget {
            message: MessageTarget {
                author_id: "peer".into(),
                message_id: format!("message-{index}"),
            },
            file_id: format!("file-{index}"),
        };
        LocateRequest {
            destination: Destination {
                room_id: "room".into(),
                session_id,
                channel: Default::default(),
            },
            ticket: SessionId::unique(),
            row: campfire_infrastructure::history::rooms::Row {
                key: MessageKey::from_parts(&target.message.author_id, &target.message.message_id),
                offset: Some(index as u64),
                received_at: 1,
                deleted: false,
            },
            target,
            own: false,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    fn finish_locator(locator: &mut Locator, session: SessionId) -> Vec<LocateResult> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut results = Vec::new();
        while !locator.pending.is_empty() {
            results.extend(locator.poll(|request| request.destination.session_id == session));
            assert!(Instant::now() < deadline, "file locator did not complete");
            if !locator.pending.is_empty() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        results
    }

    pub fn file_locator_is_bounded_reuses_worker_and_discards_replaced_sessions() {
        let (entered, started) = mpsc::sync_channel(MAX_LOCATE_JOBS);
        let (release, blocked) = mpsc::sync_channel(1);
        let mut locator = Locator::start(move |_| {
            entered.send(std::thread::current().id()).unwrap();
            blocked.recv().unwrap();
            FileStatus::Downloaded
        })
        .unwrap();
        let old = SessionId::unique();
        for index in 0..MAX_LOCATE_JOBS {
            locator.enqueue(locate_request(old, index)).unwrap();
        }
        let worker = started.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            locator.enqueue(locate_request(old, MAX_LOCATE_JOBS)),
            Err(FileError::Busy)
        );
        assert_eq!(locator.pending.len(), MAX_LOCATE_JOBS);
        let current = SessionId::unique();
        assert!(
            locator
                .poll(|request| request.destination.session_id == current)
                .is_empty()
        );
        release.send(()).unwrap();
        assert!(
            finish_locator(&mut locator, current).is_empty(),
            "old session replies cannot reach the new room"
        );
        assert!(
            started.try_recv().is_err(),
            "queued obsolete requests must skip disk access"
        );

        locator.enqueue(locate_request(current, 0)).unwrap();
        assert_eq!(
            started.recv_timeout(Duration::from_secs(3)).unwrap(),
            worker,
            "a new file reuses the same disk worker"
        );
        release.send(()).unwrap();
        let results = finish_locator(&mut locator, current);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].status, FileStatus::Downloaded);
    }

    pub fn file_locator_error_does_not_prevent_a_later_retry() {
        let mut first = true;
        let mut locator = Locator::start(move |_| {
            if std::mem::take(&mut first) {
                failed(FileOperation::Locate, FileError::ReadHistory)
            } else {
                FileStatus::Missing
            }
        })
        .unwrap();
        let session = SessionId::unique();
        locator.enqueue(locate_request(session, 0)).unwrap();
        assert_eq!(
            finish_locator(&mut locator, session)[0].status,
            failed(FileOperation::Locate, FileError::ReadHistory)
        );
        locator.enqueue(locate_request(session, 0)).unwrap();
        assert_eq!(
            finish_locator(&mut locator, session)[0].status,
            FileStatus::Missing
        );
        assert!(locator.pending.is_empty());
    }

    pub fn file_catalog_keeps_media_filters_timestamps_and_old_pages() {
        use campfire_domain::chat::media::{ChatMedia, MediaKind};
        let fixtures = campfire_infrastructure::storage::test_fixture_root();
        let root = fixtures.join(format!(
            "attachment-catalog-{}",
            campfire_infrastructure::random_id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let history = campfire_networking::history::new_storage(root.clone());
        let room = "a".repeat(64);
        let own = campfire_networking::identity::SecretKey::generate()
            .public()
            .to_string();
        for index in 0..25 {
            let message = ChatMessage {
                id: format!("message-{index}"),
                author: own.clone(),
                name: "Каталог".into(),
                text: String::new(),
                timestamp: 1000 + index,
                channel: campfire_application::room::TextChannel::Games,
                revision: None,
                attachment: None,
                reply_to: None,
                attachments: if index % 3 == 2 {
                    vec![]
                } else {
                    vec![Attachment {
                        id: format!("file-{index}"),
                        name: if index % 3 == 0 {
                            "photo.PNG".into()
                        } else {
                            "archive.zip".into()
                        },
                        size: 4,
                        sha256: "a".repeat(64),
                    }]
                },
                media: (index % 3 == 2).then(|| {
                    ChatMedia::from_encoded_png(MediaKind::Sticker, "Кот".into(), "aGVsbG8=".into())
                        .unwrap()
                }),
            };
            history.append(&room, &message, 2000 + index).unwrap();
        }
        let first = archive_page(&history, &room, &own, "", 0, FileFilter::All).unwrap();
        assert_eq!(first.entries.len(), 20);
        assert_eq!(first.pages, 2);
        assert_eq!(first.entries[0].timestamp, 1024);
        assert_eq!(
            first.entries[0].channel,
            campfire_application::room::TextChannel::Games
        );
        let old = archive_page(&history, &room, &own, "", 1, FileFilter::All).unwrap();
        assert_eq!(old.entries.len(), 5);
        assert_eq!(old.entries[4].message.message_id, "message-0");
        let media = archive_page(&history, &room, &own, "кот", 0, FileFilter::Media).unwrap();
        assert_eq!(media.entries.len(), 8);
        assert!(
            media
                .entries
                .iter()
                .all(|entry| entry.media_payload.is_some() && entry.files.is_empty())
        );
        let images = archive_page(&history, &room, &own, "", 0, FileFilter::Images).unwrap();
        assert_eq!(images.entries.len(), 9);
        let files = archive_page(&history, &room, &own, "", 0, FileFilter::Files).unwrap();
        assert_eq!(files.entries.len(), 17);
        drop(history);
        let root = root.canonicalize().unwrap();
        assert!(root.starts_with(fixtures.canonicalize().unwrap()));
        std::fs::remove_dir_all(root).unwrap();
    }

    pub fn file_progress_preserves_resume_rate_and_failure_reason() {
        use files::progress::{TransferPhase, TransferSnapshot};
        let snapshot = TransferSnapshot {
            phase: TransferPhase::Failed("Peer disconnected during transfer".into()),
            transferred: 50,
            resumed: 25,
            total: 100,
            bytes_per_second: 2500.4,
        };
        let details = transfer_details(&snapshot);
        assert_eq!(details.resumed_bytes, 25);
        assert_eq!(details.bytes_per_second, 2500);
        assert_eq!(
            details.error.as_deref(),
            Some("Peer disconnected during transfer")
        );
        assert!(matches!(
            outgoing_status(&snapshot),
            FileStatus::Failed { .. }
        ));
    }
}
