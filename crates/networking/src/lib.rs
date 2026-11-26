//! Iroh transport adapters and bounded actors for rooms and contacts.

pub(crate) mod binding;
pub mod chat;
pub mod connection_status;
pub mod contact_model;
pub mod contact_requests;
pub mod contacts;
pub mod errors;
pub(crate) mod event_queue;
pub mod files;
pub(crate) mod framing;
pub mod history;
pub mod identity;
pub mod mode;
pub mod room;
pub(crate) mod router_mapping;
pub mod session;
pub(crate) mod shared_endpoint;
pub mod video_wire;
pub mod vpn_bypass;

pub use campfire_domain::{calls as call_states, voice_channels};

mod clock;
mod identifiers {
    #[cfg(feature = "test-support")]
    pub use campfire_domain::chat::valid_id;
    pub use campfire_infrastructure::random_id;
}
mod profile_presence {
    #[cfg(feature = "test-support")]
    pub use campfire_application::profile::status::Mode as PresenceMode;
    pub use campfire_application::profile::status::ProfilePresence;
}
mod storage {
    #[cfg(feature = "test-support")]
    pub(crate) use crate::test_support::{initialize, test_fixture_root};
    pub use campfire_infrastructure::storage::*;
}

#[cfg(feature = "test-support")]
pub(crate) mod reconnect_fixture;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
#[cfg(feature = "test-support")]
pub mod udp_fixture;
#[cfg(all(feature = "test-support", windows))]
pub(crate) mod udp_source_retry_tests;

#[cfg(feature = "test-support")]
pub(crate) mod load_profile;
#[cfg(feature = "test-support")]
pub(crate) mod network_resume;
#[cfg(feature = "test-support")]
mod parser_mutations;
#[cfg(feature = "test-support")]
pub mod process_resources;
#[cfg(feature = "test-support")]
pub mod voice_timing_fixture;

#[cfg(feature = "test-support")]
use test_support::validate_ui_fixture_directory;

#[cfg(feature = "test-support")]
pub mod fixture_cases;
