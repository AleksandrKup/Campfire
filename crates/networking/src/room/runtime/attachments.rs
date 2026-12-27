use super::super::{Command, Event, InternalRoomEvent, Member, random_id, timestamp};
use super::ConnectedPeers;
use crate::{
    chat::{ChatMessage, MAX_CHAT_MESSAGE_BYTES},
    files::{DownloadRequest, Registry, progress::TransferProgress, uploads::Uploads},
    history::HistoryService,
};
use campfire_application::{
    chat::attachment_storage::{DownloadStorage, LocalCopies, OutgoingAttachments, PreparedBatch},
    room::notice::Notice,
};
use campfire_domain::chat::{attachments::Attachment, channels::TextChannel};
use iroh::endpoint::Connection;
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio::{
    sync::{Semaphore, mpsc},
    task::JoinHandle,
};

struct ActiveDownload {
    progress: Arc<TransferProgress>,
    worker: JoinHandle<()>,
}

pub(super) struct FileTransfers<Storage> {
    storage: Storage,
    registry: Registry,
    uploads: Uploads,
    downloads: HashMap<String, ActiveDownload>,
    verifications: HashMap<String, JoinHandle<()>>,
    verification_slots: Arc<Semaphore>,
}

impl<Storage: OutgoingAttachments + DownloadStorage + LocalCopies + Clone + 'static>
    FileTransfers<Storage>
{
    pub(super) async fn restore(
        storage: Storage,
        uploads: Uploads,
        history: Option<HistoryService>,
        chats: PathBuf,
        restored_room: String,
        restored_author: String,
    ) -> anyhow::Result<Self> {
        let registry = Registry::default();
        let restored_files = storage.clone();
        let published = tokio::task::spawn_blocking(move || {
            let fallback;
            let archive = match history.as_deref() {
                Some(history) => history,
                None => {
                    fallback = crate::history::new_storage(chats);
                    &fallback
                }
            };
            crate::files::published_snapshots(
                &restored_files,
                archive,
                &restored_room,
                &restored_author,
            )
        })
        .await?;
        match published {
            Ok(published) => {
                for (message, attachments) in published.messages {
                    uploads.publish(message, attachments);
                }
                *registry.write().await = published.files;
            }
            Err(error) => eprintln!("outgoing room attachments: {error:#}"),
        }
        Ok(Self {
            storage,
            registry,
            uploads,
            downloads: HashMap::new(),
            verifications: HashMap::new(),
            verification_slots: Arc::new(Semaphore::new(2)),
        })
    }

    pub(super) fn serve(&self, connection: &Connection) {
        crate::files::serve(
            connection.clone(),
            self.registry.clone(),
            self.uploads.clone(),
        );
    }

    pub(super) fn revoke_message(&self, message_id: &str) {
        self.uploads.revoke_message(message_id);
    }

    pub(super) async fn prepare(
        &self,
        paths: Vec<PathBuf>,
        clipboard_images: Vec<Arc<[u8]>>,
        channel: TextChannel,
        text: String,
        internal: &mpsc::Sender<InternalRoomEvent>,
        events: &mpsc::Sender<Event>,
    ) {
        if text.len() > MAX_CHAT_MESSAGE_BYTES {
            let _ = events.send(Event::Status(Notice::MessageTooLong)).await;
            let _ = events
                .send(Event::FileOfferFinished { success: false })
                .await;
            return;
        }
        let attachment_files = self.storage.clone();
        let sender = internal.clone();
        let events = events.clone();
        tokio::spawn(async move {
            match attachment_files
                .prepare_batch(paths, clipboard_images)
                .await
            {
                Ok(batch) => {
                    let _ = sender
                        .send(InternalRoomEvent::PreparedFiles {
                            batch,
                            channel,
                            text,
                        })
                        .await;
                }
                Err(_) => {
                    let _ = events.send(Event::Status(Notice::FilesNotSent)).await;
                    let _ = events
                        .send(Event::FileOfferFinished { success: false })
                        .await;
                }
            }
        });
    }

    pub(super) async fn download(
        &mut self,
        peer: &str,
        request: DownloadRequest,
        peers: &ConnectedPeers,
        events: &mpsc::Sender<Event>,
    ) {
        self.downloads
            .retain(|_, download| !download.worker.is_finished());
        if self
            .downloads
            .get(&request.attachment.id)
            .is_some_and(|download| download.progress.snapshot().phase.active())
        {
            request.progress.fail(&anyhow::anyhow!(
                "Этот файл уже скачивается другим заданием"
            ));
            return;
        }
        if let Some((_, connection, _)) = peers.get(peer) {
            let DownloadRequest {
                attachment,
                progress,
            } = request;
            let connection = connection.clone();
            let attachment_files = self.storage.clone();
            let events = events.clone();
            let transfer_progress = progress.clone();
            let id = attachment.id.clone();
            let worker = tokio::spawn(async move {
                let id = attachment.id.clone();
                match crate::files::download(
                    connection,
                    attachment,
                    &attachment_files,
                    transfer_progress.clone(),
                )
                .await
                {
                    Ok(path) => {
                        let _ = events.send(Event::FileSaved { id, path }).await;
                    }
                    Err(_) => {
                        let status = if transfer_progress.is_cancelled() {
                            Notice::DownloadCancelled
                        } else {
                            Notice::DownloadFailed
                        };
                        let _ = events.send(Event::Status(status)).await;
                    }
                }
            });
            self.downloads
                .insert(id, ActiveDownload { progress, worker });
        } else if !request.discard_cancelled(&self.storage).await {
            request
                .progress
                .fail(&anyhow::anyhow!("Отправитель файла сейчас не в сети"));
            let _ = events.send(Event::Status(Notice::SenderOffline)).await;
        }
    }

    pub(super) fn verify(
        &mut self,
        attachment: Attachment,
        internal: &mpsc::Sender<InternalRoomEvent>,
    ) {
        if self.verifications.contains_key(&attachment.id) {
            return;
        }
        let id = attachment.id.clone();
        let attachment_files = self.storage.clone();
        let internal = internal.clone();
        let slots = self.verification_slots.clone();
        let worker = tokio::spawn(async move {
            let result = async {
                let _permit = slots.acquire_owned().await?;
                attachment_files
                    .verify_download(&attachment)
                    .await
                    .map_err(anyhow::Error::from_boxed)
            }
            .await;
            let _ = internal
                .send(InternalRoomEvent::VerifiedFile {
                    id: attachment.id,
                    result: result.map_err(|error: anyhow::Error| format!("{error:#}")),
                })
                .await;
        });
        self.verifications.insert(id, worker);
    }

    pub(super) fn finish_verification(&mut self, id: &str) {
        self.verifications.remove(id);
    }

    pub(super) async fn publish(
        &self,
        batch: PreparedBatch,
        channel: TextChannel,
        text: String,
        own: &Member,
        own_id: &str,
    ) -> ChatMessage {
        let mut published = self.registry.write().await;
        let attachments = batch
            .snapshots
            .into_iter()
            .map(|snapshot| {
                let attachment = snapshot.attachment;
                published.insert(attachment.id.clone(), (attachment.clone(), snapshot.path));
                attachment
            })
            .collect();
        drop(published);
        let message = ChatMessage {
            channel,
            revision: None,
            id: random_id(),
            author: own_id.to_owned(),
            name: own.name.clone(),
            text,
            timestamp: timestamp(),
            attachment: None,
            attachments,
            media: None,
            reply_to: None,
        };
        self.uploads.publish(
            message.id.clone(),
            message.files().map(|file| file.id.clone()).collect(),
        );
        message
    }

    pub(super) async fn stop(&mut self, commands: &mut mpsc::Receiver<Command>) {
        commands.close();
        for download in self.downloads.values() {
            download.progress.pause_download();
        }
        for worker in self.verifications.values() {
            worker.abort();
        }
        for (_, worker) in self.verifications.drain() {
            let _ = worker.await;
        }
        for (_, download) in self.downloads.drain() {
            let _ = download.worker.await;
        }
        // The shutdown signal can beat commands that the session already queued.
        while let Ok(command) = commands.try_recv() {
            if let Command::Download { request, .. } = command {
                request.discard_cancelled(&self.storage).await;
            }
        }
    }
}
