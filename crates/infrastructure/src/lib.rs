//! Portable filesystem and platform adapters.

pub mod history;
mod identifiers;
pub mod network_resume;
pub mod platform_files;
pub mod storage;

pub use identifiers::random_id;
