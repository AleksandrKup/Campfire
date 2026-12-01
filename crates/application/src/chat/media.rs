//! Read built-in and personal chat media packs through an outbound port.

use std::{fmt, future::Future, path::PathBuf, pin::Pin, sync::Arc};

use super::{ImagePixels, MediaKind, room_files::ImageLoad};
pub use campfire_domain::chat::MAX_CHAT_MESSAGE_BYTES;
pub use campfire_domain::chat::media::{ChatMedia, MAX_IMAGE_BYTES, MAX_NAME_CHARACTERS};

#[derive(Clone)]
pub struct PackEntry {
    pub pack: Option<String>,
    pub name: String,
    pub source: PackSource,
}

impl fmt::Debug for PackEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PackEntry")
            .field("pack", &self.pack)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub enum PackSource {
    Bundled(&'static [u8]),
    Personal(PathBuf),
}

pub struct PackPreview {
    pub media: Arc<ChatMedia>,
    pub thumbnail: ImagePixels,
}

#[derive(Debug, Clone, Copy)]
pub enum Error {
    Catalog,
    Directory,
}

pub type Task<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub trait Library: Send + Sync {
    fn entries(&self, kind: MediaKind) -> Task<Result<Vec<PackEntry>, Error>>;
    fn previews(&self, kind: MediaKind, entries: Vec<PackEntry>) -> Task<Vec<PackPreview>>;
    fn message_image(&self, media: Arc<ChatMedia>) -> ImageLoad;
    fn open_pack_directory(&self, kind: MediaKind) -> Task<Result<(), Error>>;
}
