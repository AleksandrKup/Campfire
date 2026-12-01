pub mod progress;

use campfire_domain::chat::attachments::Attachment;
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio::sync::RwLock;

#[cfg(feature = "test-support")]
#[path = "fixture_batch.rs"]
pub(crate) mod batch;
#[cfg(feature = "test-support")]
mod fixture_store;
pub(crate) mod published;
#[cfg(feature = "test-support")]
pub(crate) mod resume_tests;
#[cfg(feature = "test-support")]
pub(crate) mod tests;
pub(crate) mod transfer;
pub(crate) mod uploads;

#[cfg(feature = "test-support")]
use crate::identifiers::valid_id;
#[cfg(feature = "test-support")]
use campfire_infrastructure::attachments::test_support::{native_filename, safe_name};
#[cfg(feature = "test-support")]
use fixture_store::{
    existing_download, existing_outgoing, prepare, prepare_batch, restore, verify_download,
};
pub(crate) use published::published_snapshots;
pub use transfer::download;
pub(crate) use transfer::serve;
#[cfg(feature = "test-support")]
use transfer::{receive_download, receive_download_with_open};

pub type Registry = Arc<RwLock<HashMap<String, (Attachment, PathBuf)>>>;
#[cfg(feature = "test-support")]
pub(crate) static FIXTURE_SEND_DELAY_MILLISECONDS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
