pub mod progress;

use crate::chat::attachments::Attachment;
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio::sync::RwLock;

#[cfg(test)]
#[path = "fixture_batch.rs"]
mod batch;
#[cfg(test)]
mod fixture_store;
mod published;
#[cfg(test)]
mod resume_tests;
#[cfg(test)]
mod tests;
mod transfer;
pub(crate) mod uploads;

#[cfg(test)]
use crate::identifiers::valid_id;
#[cfg(test)]
use campfire_infrastructure::attachments::test_support::{native_filename, safe_name};
#[cfg(test)]
use fixture_store::{
    existing_download, existing_outgoing, prepare, prepare_batch, restore, verify_download,
};
pub(crate) use published::published_snapshots;
pub use transfer::download;
pub(crate) use transfer::serve;
#[cfg(test)]
use transfer::{receive_download, receive_download_with_open};

pub type Registry = Arc<RwLock<HashMap<String, (Attachment, PathBuf)>>>;
#[cfg(test)]
pub(crate) static FIXTURE_SEND_DELAY_MILLISECONDS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
