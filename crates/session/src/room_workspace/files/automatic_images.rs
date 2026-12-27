//! Queue only newly received image offers. Manual transfers share the same progress and cancellation.
use super::{ActiveFile, MAX_ACTIVE_TRANSFERS, Output, Session, Transfers, send};
use crate::chat::{ChatMessage, attachments::Attachment};
use campfire_application::{
    chat::{
        attachment_storage::LocalCopies,
        room_actions::MessageTarget,
        room_files::{Destination, FileStatus, FileTarget, FileUpdate, supports_image},
    },
    room::RoomEvent,
    session::SessionId,
};
use campfire_networking::{files::DownloadRequest, identity::EndpointId, room::Command};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const MAX_PENDING: usize = 64;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(super) struct Offer {
    target: FileTarget,
    peer: EndpointId,
    file: Attachment,
    channel: campfire_application::room::TextChannel,
    retry_at: Option<Instant>,
}

#[derive(Default)]
pub(super) struct AutomaticImages {
    pending: VecDeque<Offer>,
}

impl Transfers {
    pub(in crate::room_workspace) fn enqueue_images(
        &mut self,
        message: &ChatMessage,
        own_id: &str,
    ) {
        if message.author == own_id || message.is_deleted() {
            return;
        }
        let Ok(peer) = message.author.parse() else {
            return;
        };
        for file in message
            .files()
            .filter(|file| (1..=MAX_BYTES).contains(&file.size) && supports_image(&file.name))
        {
            if self.automatic.pending.len() >= MAX_PENDING {
                break;
            }
            if self.active.contains_key(&file.id)
                || self
                    .automatic
                    .pending
                    .iter()
                    .any(|entry| entry.file.id == file.id)
            {
                continue;
            }
            self.automatic.pending.push_back(Offer {
                target: FileTarget {
                    message: MessageTarget {
                        author_id: message.author.clone(),
                        message_id: message.id.clone(),
                    },
                    file_id: file.id.clone(),
                },
                peer,
                file: file.clone(),
                channel: message.channel,
                retry_at: None,
            });
        }
    }

    pub(in crate::room_workspace) fn forget_message(&mut self, message: &ChatMessage) {
        let matches = |target: &FileTarget| {
            target.message.author_id == message.author && target.message.message_id == message.id
        };
        self.automatic
            .pending
            .retain(|entry| !matches(&entry.target));
        for active in self
            .active
            .values_mut()
            .filter(|file| file.automatic.is_some() && matches(&file.target))
        {
            active.cancel_requested = true;
            if let Some(progress) = &active.progress {
                progress.cancel();
            }
        }
    }
}

impl AutomaticImages {
    pub(super) fn retry(&mut self, mut offer: Offer) {
        if offer.retry_at.is_none() && self.pending.len() < MAX_PENDING {
            offer.retry_at = Some(Instant::now() + Duration::from_secs(2));
            self.pending.push_back(offer);
        }
    }

    pub(super) fn forget(&mut self, id: &str) {
        self.pending.retain(|offer| offer.file.id != id);
    }
}

impl Session {
    pub(in crate::room_workspace) fn start_next_image(
        &mut self,
        files: &impl LocalCopies,
        output: &Output<RoomEvent>,
    ) {
        let transfers = &mut self.transfers;
        if transfers.automatic.pending.is_empty()
            || transfers.active.len() >= MAX_ACTIVE_TRANSFERS
            || transfers
                .active
                .values()
                .any(|file| file.automatic.is_some())
        {
            return;
        }
        let Some(room) = &self.room else {
            return;
        };
        let now = Instant::now();
        let pending = &mut transfers.automatic.pending;
        let Some(index) = pending.iter().position(|offer| {
            offer.retry_at.is_none_or(|at| at <= now)
                && self
                    .members
                    .iter()
                    .any(|member| member.address.id == offer.peer)
        }) else {
            return;
        };
        let Some(offer) = pending.remove(index) else {
            return;
        };
        if transfers.active.contains_key(&offer.file.id) {
            return;
        }
        let destination = Destination {
            room_id: room.id.clone(),
            session_id: self.connection.identity(),
            channel: offer.channel,
        };
        let ticket = SessionId::unique();
        let local = files.existing_download(&offer.file).is_some();
        let mut progress = None;
        if !local
            && self
                .connection
                .commands()
                .try_send_with(&mut || {
                    let request = DownloadRequest::from(offer.file.clone());
                    progress = Some(request.progress());
                    Command::Download {
                        peer: offer.target.message.author_id.clone(),
                        request,
                    }
                })
                .is_err()
        {
            pending.push_front(offer);
            return;
        }
        send(
            output,
            destination.clone(),
            ticket,
            FileUpdate::Automatic {
                target: offer.target.clone(),
            },
        );
        let active = ActiveFile {
            destination,
            ticket,
            target: offer.target.clone(),
            progress,
            last_status: FileStatus::Queued,
            cancel_requested: false,
            automatic: Some(offer),
        };
        if local {
            active.report(output, FileStatus::Downloaded);
        } else {
            transfers
                .active
                .insert(active.target.file_id.clone(), active);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_remote_images_are_eligible_and_a_failed_offer_retries_once() {
        let author = campfire_networking::identity::peer_id(&[17; 32]).to_string();
        let file = |id: &str, name: &str, size: u64| serde_json::json!({"id":id,"name":name,"size":size,"sha256":"a".repeat(64)});
        let message:ChatMessage = serde_json::from_value(serde_json::json!({
            "author":author, "id":"message", "name":"sender", "timestamp":1,"text":"",
            "attachments":[file("image","photo.JPG",MAX_BYTES),file("large","large.png",MAX_BYTES+1),file("notes","note.txt",20)]
        })).unwrap();
        let mut transfers = Transfers::default();
        transfers.enqueue_images(&message, &author);
        assert!(transfers.automatic.pending.is_empty());
        transfers.enqueue_images(&message, "local");
        transfers.enqueue_images(&message, "local");
        assert_eq!(transfers.automatic.pending.len(), 1);
        let offer = transfers.automatic.pending.pop_front().unwrap();
        assert_eq!(offer.file.id, "image");
        let now = Instant::now();
        transfers.automatic.retry(offer);
        let retry = transfers.automatic.pending.pop_front().unwrap();
        assert!(retry.retry_at.unwrap() >= now + Duration::from_secs(2));
        transfers.automatic.retry(retry);
        assert!(transfers.automatic.pending.is_empty());
        transfers.enqueue_images(&message, "local");
        transfers.forget_message(&message);
        assert!(transfers.automatic.pending.is_empty());
    }
}
