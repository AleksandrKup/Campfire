use super::Campfire;
use crate::{
    media::image_preview,
    networking::{
        files::{Attachment, progress::TransferPhase},
        room::{ChatMessage, Command, Member},
    },
};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_AUTOMATIC_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PENDING_IMAGES: usize = 64;
type Transfers = HashMap<String, Arc<crate::networking::files::progress::TransferProgress>>;

struct ImageDownload {
    peer: String,
    message_id: String,
    attachment: Attachment,
    retry_after: Option<Instant>,
}

#[derive(Default)]
pub(super) struct AutomaticImages {
    pending: VecDeque<ImageDownload>,
    active: Option<ImageDownload>,
}

impl AutomaticImages {
    pub(super) fn enqueue(&mut self, message: &ChatMessage, own_id: &str) {
        if message.author == own_id || message.is_deleted() {
            return;
        }
        for attachment in message.files() {
            if self.pending.len() >= MAX_PENDING_IMAGES {
                break;
            }
            if (1..=MAX_AUTOMATIC_IMAGE_BYTES).contains(&attachment.size)
                && image_preview::is_supported_name(&attachment.name)
                && !self
                    .pending
                    .iter()
                    .chain(self.active.iter())
                    .any(|entry| entry.attachment.id == attachment.id)
            {
                self.pending.push_back(ImageDownload {
                    peer: message.author.clone(),
                    message_id: message.id.clone(),
                    attachment: attachment.clone(),
                    retry_after: None,
                });
            }
        }
    }

    pub(super) fn saved(&mut self, id: &str) -> bool {
        self.pending.retain(|entry| entry.attachment.id != id);
        if self
            .active
            .as_ref()
            .is_some_and(|entry| entry.attachment.id == id)
        {
            self.active = None;
            true
        } else {
            false
        }
    }

    pub(super) fn forget(&mut self, message: &ChatMessage, downloads: &Transfers) {
        let is_message =
            |entry: &ImageDownload| entry.peer == message.author && entry.message_id == message.id;
        self.pending.retain(|entry| !is_message(entry));
        if let Some(entry) = &self.active
            && is_message(entry)
        {
            if let Some(transfer) = downloads.get(&entry.attachment.id) {
                transfer.cancel();
            }
            self.active = None;
        }
    }

    fn poll(
        &mut self,
        commands: &tokio::sync::mpsc::Sender<Command>,
        online: impl Fn(&str) -> bool,
        downloaded: &HashMap<String, PathBuf>,
        downloads: &mut Transfers,
        now: Instant,
    ) {
        if let Some(entry) = &self.active {
            match downloads
                .get(&entry.attachment.id)
                .map(|progress| progress.snapshot().phase)
            {
                Some(TransferPhase::Cancelled) => self.active = None,
                Some(TransferPhase::Failed(_)) => {
                    let mut failed = self.active.take().unwrap();
                    if failed.retry_after.is_none() && self.pending.len() < MAX_PENDING_IMAGES {
                        failed.retry_after = Some(now + Duration::from_secs(2));
                        self.pending.push_back(failed);
                    }
                }
                _ => return,
            }
        }
        self.pending.retain(|entry| {
            !downloaded.contains_key(&entry.attachment.id)
                && downloads
                    .get(&entry.attachment.id)
                    .is_none_or(|progress| progress.snapshot().phase != TransferPhase::Cancelled)
        });
        let Some(index) = self.pending.iter().position(|entry| {
            online(&entry.peer)
                && entry
                    .retry_after
                    .is_none_or(|retry_after| retry_after <= now)
        }) else {
            return;
        };
        let entry = &self.pending[index];
        let already_requested = downloads.get(&entry.attachment.id).is_some_and(|progress| {
            let phase = progress.snapshot().phase;
            phase.active() || phase == TransferPhase::Complete
        });
        if !already_requested {
            if commands
                .try_send(Command::Download {
                    peer: entry.peer.clone(),
                    attachment: entry.attachment.clone(),
                })
                .is_err()
            {
                return;
            }
            downloads.remove(&entry.attachment.id);
        }
        self.active = self.pending.remove(index);
    }
}

impl Campfire {
    pub(super) fn poll_automatic_images(&mut self) {
        let Some(handle) = &self.room.handle else {
            return;
        };
        let members: &[Member] = &self.room.members;
        self.chat.automatic_images.poll(
            &handle.commands,
            |peer| {
                peer.parse()
                    .is_ok_and(|id| members.iter().any(|member| member.address.id == id))
            },
            &self.chat.downloaded,
            &mut self.chat.downloads,
            Instant::now(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_images_wait_for_the_sender_and_use_the_standard_download_command() {
        let message: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": "message",
            "author": "sender",
            "name": "Sender",
            "text": "",
            "timestamp": 1,
            "attachments": [
                {"id":"photo", "name":"photo.PNG", "size":128, "sha256":"a".repeat(64)},
                {"id":"large", "name":"large.jpeg", "size":MAX_AUTOMATIC_IMAGE_BYTES + 1, "sha256":"b".repeat(64)},
                {"id":"document", "name":"notes.txt", "size":128, "sha256":"c".repeat(64)}
            ]
        })).unwrap();
        let mut images = AutomaticImages::default();
        images.enqueue(&message, "sender");
        assert!(images.pending.is_empty());
        images.enqueue(&message, "another peer");
        images.enqueue(&message, "another peer");
        assert_eq!(images.pending.len(), 1);
        let (commands, mut receiver) = tokio::sync::mpsc::channel(1);
        let stored = HashMap::new();
        let mut transfers = Transfers::new();
        let now = Instant::now();
        images.poll(&commands, |_| false, &stored, &mut transfers, now);
        assert!(receiver.try_recv().is_err());
        commands.try_send(Command::Stop).unwrap();
        images.poll(&commands, |_| true, &stored, &mut transfers, now);
        assert!(matches!(receiver.try_recv().unwrap(), Command::Stop));
        assert_eq!(images.pending.len(), 1);
        images.poll(
            &commands,
            |peer| peer == "sender",
            &stored,
            &mut transfers,
            now,
        );
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Command::Download { peer, attachment } if peer == "sender" && attachment.id == "photo"
        ));
        images.poll(&commands, |_| true, &stored, &mut transfers, now);
        assert!(receiver.try_recv().is_err());
        assert!(images.saved("photo"));
        assert!(images.pending.is_empty() && images.active.is_none());
    }
}
