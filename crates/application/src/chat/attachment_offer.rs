use campfire_domain::chat::channels::TextChannel;
use std::{path::PathBuf, sync::Arc};

pub struct AttachmentOffer {
    pub paths: Vec<PathBuf>,
    pub clipboard_images: Vec<Arc<[u8]>>,
    pub channel: TextChannel,
    pub caption: String,
}

impl AttachmentOffer {
    pub fn count(&self) -> usize {
        self.paths.len() + self.clipboard_images.len()
    }
}

pub trait AttachmentOutbox {
    /// Queue the entire message, or return it intact so the user can retry.
    fn try_offer(&self, offer: AttachmentOffer) -> Result<(), AttachmentOffer>;
}
