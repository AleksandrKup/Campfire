//! Persistence and orchestration for the signed-in desktop workspace.

mod event_signal;
mod pins;
pub mod profile_backup;
mod profile_edit;
pub mod profile_import;
pub mod profile_settings;
mod room_entry;
mod worker;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use chat::test_support as chat_test_support;

use campfire_infrastructure::{profile_keys, storage};

pub mod platform;
pub mod room_workspace;

mod chat;
mod clock;
mod notification_sounds;
mod identifiers {
    pub use campfire_infrastructure::random_id;
}
mod history {
    pub use campfire_networking::history::{
        HistoryService, Index, RoomArchive as DesktopHistory, SaveEvent,
    };
}
