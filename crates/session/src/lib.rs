//! Persistence and orchestration for the signed-in desktop workspace.

mod event_signal;
mod pins;
pub mod profile_backup;
pub mod profile_edit;
pub mod profile_import;
pub mod profile_settings;
pub mod room_entry;
pub mod worker;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use event_signal::test_support;

use campfire_infrastructure::{profile_keys, storage};

pub mod platform;
pub mod room_workspace;

#[doc(hidden)]
pub mod chat;
mod clock;
#[doc(hidden)]
pub mod notification_sounds;
mod identifiers {
    pub use campfire_infrastructure::random_id;
}
mod history {
    pub use campfire_networking::history::{
        HistoryService, Index, RoomArchive as DesktopHistory, SaveEvent,
    };
}
