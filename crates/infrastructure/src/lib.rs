//! Portable filesystem and platform adapters.

pub mod attachment_preview;
pub mod attachments;
pub mod chat_media;
pub mod game_activity;
pub mod history;
mod identifiers;
pub mod network_resume;
pub mod notifications;
pub mod platform_files;
pub mod profile_avatar;
pub mod profile_backup;
pub mod profile_fingerprint;
pub mod profile_keys;
pub mod reports;
pub mod steam;
pub mod storage;
pub mod storage_usage;
pub mod youtube_preview;

pub use identifiers::random_id;
