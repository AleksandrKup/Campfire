use super::{Attachment, progress::TransferProgress};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
};

const RECENT_UPLOADS: usize = 32;

#[derive(Clone)]
pub(crate) struct Upload {
    attachment_id: String,
    pub peer_id: String,
    pub progress: Arc<TransferProgress>,
}

#[derive(Clone, Default)]
pub(crate) struct Uploads(Arc<Mutex<UploadState>>);

#[derive(Default)]
struct UploadState {
    transfers: VecDeque<Upload>,
    publications: HashMap<String, Vec<String>>,
    revoked: HashSet<String>,
}

impl Uploads {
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
        if uploads.revoked.contains(&attachment.id) {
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
