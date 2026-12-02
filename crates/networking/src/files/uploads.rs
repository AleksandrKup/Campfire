use super::{Attachment, progress::TransferProgress};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
};

const RECENT_UPLOADS: usize = 32;

#[derive(Clone)]
pub(crate) struct Upload {
    attachment_id: String,
    name: String,
    pub peer_id: String,
    pub progress: Arc<TransferProgress>,
}

#[derive(Clone, Default)]
pub(crate) struct Uploads(Arc<Mutex<UploadState>>);

#[derive(Default)]
struct UploadState {
    restarting: bool,
    transfers: VecDeque<Upload>,
    publications: HashMap<String, Vec<String>>,
    revoked: HashSet<String>,
}

/// Reserves an idle upload service for the portable installer.
pub struct UploadPause {
    uploads: Uploads,
}

impl Drop for UploadPause {
    fn drop(&mut self) {
        self.uploads.0.lock().unwrap().restarting = false;
    }
}

impl Uploads {
    pub(crate) fn snapshot(&self) -> Vec<super::progress::OutgoingTransfer> {
        self.0
            .lock()
            .unwrap()
            .transfers
            .iter()
            .map(|upload| super::progress::OutgoingTransfer {
                attachment_id: upload.attachment_id.clone(),
                name: upload.name.clone(),
                recipient: upload.peer_id.clone(),
                progress: upload.progress.snapshot(),
            })
            .collect()
    }

    pub(crate) fn cancel(&self, attachment: &str, recipient: &str) {
        for upload in &self.0.lock().unwrap().transfers {
            if upload.attachment_id == attachment && upload.peer_id == recipient {
                upload.progress.cancel();
            }
        }
    }
    pub(crate) fn pause_when_idle(&self) -> Option<UploadPause> {
        let mut state = self.0.lock().unwrap();
        if state.restarting
            || state
                .transfers
                .iter()
                .any(|upload| upload.progress.is_active())
        {
            return None;
        }
        state.restarting = true;
        Some(UploadPause {
            uploads: self.clone(),
        })
    }

    pub(crate) fn publish(&self, message: String, attachments: Vec<String>) {
        self.0
            .lock()
            .unwrap()
            .publications
            .insert(message, attachments);
    }

    pub(crate) fn revoke_message(&self, message: &str) {
        let mut uploads = self.0.lock().unwrap();
        let Some(attachments) = uploads.publications.remove(message) else {
            return;
        };
        for upload in &uploads.transfers {
            if attachments.contains(&upload.attachment_id) {
                upload.progress.revoke_upload();
            }
        }
        uploads.revoked.extend(attachments);
    }

    pub(super) fn start(
        &self,
        peer_id: &str,
        attachment: &Attachment,
        resume_offset: u64,
    ) -> Option<Arc<TransferProgress>> {
        let mut uploads = self.0.lock().unwrap();
        if uploads.restarting || uploads.revoked.contains(&attachment.id) {
            return None;
        }
        let progress = Arc::new(TransferProgress::new(attachment.size));
        progress.resume_from(resume_offset);
        uploads.transfers.retain(|upload| {
            upload.peer_id != peer_id
                || upload.attachment_id != attachment.id
                || upload.progress.is_active()
        });
        uploads.transfers.push_front(Upload {
            attachment_id: attachment.id.clone(),
            name: attachment.name.clone(),
            peer_id: peer_id.into(),
            progress: progress.clone(),
        });
        Some(progress)
    }

    pub(super) fn trim_finished(&self) {
        let mut finished = 0;
        self.0.lock().unwrap().transfers.retain(|upload| {
            if upload.progress.is_active() {
                return true;
            }
            finished += 1;
            finished <= RECENT_UPLOADS
        });
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn for_attachment(&self, attachment_id: &str) -> Vec<Upload> {
        self.0
            .lock()
            .unwrap()
            .transfers
            .iter()
            .filter(|upload| upload.attachment_id == attachment_id)
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_waits_for_transfers_and_releases_admission_if_installation_fails() {
        let uploads = Uploads::default();
        let attachment = Attachment {
            id: "a".into(),
            name: "file".into(),
            size: 5,
            sha256: String::new(),
        };
        let progress = uploads.start("peer", &attachment, 0).unwrap();
        assert!(uploads.pause_when_idle().is_none());
        progress.complete();
        let pause = uploads.pause_when_idle().unwrap();
        assert!(uploads.start("other", &attachment, 0).is_none());
        assert!(uploads.pause_when_idle().is_none());
        drop(pause);
        assert!(uploads.start("other", &attachment, 0).is_some());
    }
}
