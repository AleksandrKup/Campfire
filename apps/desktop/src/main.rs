#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bootstrap;
#[path = "support/build_info.rs"]
mod build_info;
#[path = "features/chat/mod.rs"]
mod chat;
#[path = "support/clock.rs"]
mod clock;
#[path = "features/contacts.rs"]
mod contacts;
#[cfg(windows)]
#[path = "adapters/platform/desktop_integration/mod.rs"]
mod desktop_integration;
#[cfg(target_os = "linux")]
#[path = "adapters/platform/desktop_integration/linux.rs"]
mod desktop_integration;
#[cfg(test)]
#[path = "support/diagnostics.rs"]
mod diagnostics;
#[path = "features/friend_requests.rs"]
mod friend_requests;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Preserve serialized game preferences and the platform probe for the Iced settings migration"
    )
)]
#[path = "adapters/platform/game_activity/mod.rs"]
mod game_activity;
#[cfg(test)]
#[path = "adapters/platform/global_shortcuts/mod.rs"]
mod global_shortcuts;
#[path = "adapters/history/mod.rs"]
mod history;
#[path = "support/identifiers.rs"]
mod identifiers;
#[cfg(test)]
#[path = "fixtures/load_profile.rs"]
mod load_profile;
#[path = "support/localization.rs"]
mod localization;
#[path = "adapters/media/mod.rs"]
mod media;
#[cfg(test)]
#[path = "adapters/network_resume.rs"]
mod network_resume;
#[path = "adapters/networking/mod.rs"]
mod networking;
#[path = "features/notification_sounds.rs"]
mod notification_sounds;
#[cfg(test)]
#[path = "fixtures/parser_mutations.rs"]
mod parser_mutations;
#[path = "adapters/portable_update/mod.rs"]
mod portable_update;
#[cfg(test)]
#[path = "fixtures/process_resources/mod.rs"]
mod process_resources;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Reuse the backup adapter when portable profile settings move to Iced"
    )
)]
#[path = "adapters/profile/profile_backup.rs"]
mod profile_backup;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "The startup restore path shares this adapter with the pending Iced import form"
    )
)]
#[path = "adapters/profile/profile_import.rs"]
mod profile_import;
#[path = "adapters/profile/profile_keys/mod.rs"]
mod profile_keys;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Preserve profile presence and call controls for subsequent Iced screens"
    )
)]
#[path = "features/profile_presence.rs"]
mod profile_presence;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Keep profile fields and accessors for media and contacts settings pending Iced controls"
    )
)]
#[path = "adapters/profile/profile_settings.rs"]
mod profile_settings;
#[path = "adapters/platform/steam/mod.rs"]
mod steam;
#[path = "adapters/filesystem/storage.rs"]
mod storage;
#[cfg(test)]
#[path = "fixtures/storage_usage.rs"]
mod storage_usage;
#[path = "adapters/third_party_notices/mod.rs"]
mod third_party_notices;
#[cfg(all(test, windows))]
#[path = "fixtures/voice_probe/mod.rs"]
mod voice_probe;
#[cfg(test)]
#[path = "fixtures/voice_timing_fixture/mod.rs"]
mod voice_timing_fixture;

use campfire_domain::{calls as call_states, voice_channels};

#[cfg(test)]
#[path = "../../../crates/domain/src/calls/tests.rs"]
mod call_states_tests;

#[cfg(any(test, feature = "ui-fixture"))]
#[path = "fixtures/ui_slot.rs"]
mod ui_slot;
#[cfg(any(test, feature = "ui-fixture"))]
use ui_slot::validate_ui_fixture_directory;

fn main() {
    bootstrap::run();
}
