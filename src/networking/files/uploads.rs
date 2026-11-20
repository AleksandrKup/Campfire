use super::{Attachment, progress::TransferProgress};
use std::{
    collections::VecDeque,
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
pub(crate) struct Uploads(Arc<Mutex<VecDeque<Upload>>>);

impl Uploads {
    pub(super) fn start(
        &self,
        peer_id: &str,
        attachment: &Attachment,
        resume_offset: u64,
    ) -> Arc<TransferProgress> {
        let progress = Arc::new(TransferProgress::new(attachment.size));
        progress.resume_from(resume_offset);
        let mut uploads = self.0.lock().unwrap();
        uploads.retain(|upload| {
            upload.peer_id != peer_id
                || upload.attachment_id != attachment.id
                || upload.progress.is_active()
        });
        uploads.push_front(Upload {
            attachment_id: attachment.id.clone(),
            peer_id: peer_id.into(),
            progress: progress.clone(),
        });
        progress
    }

    pub(super) fn trim_finished(&self) {
        let mut finished = 0;
        self.0.lock().unwrap().retain(|upload| {
            if upload.progress.is_active() {
                return true;
            }
            finished += 1;
            finished <= RECENT_UPLOADS
        });
    }

    pub(crate) fn for_attachment(&self, attachment_id: &str) -> Vec<Upload> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|upload| upload.attachment_id == attachment_id)
            .cloned()
            .collect()
    }
}
