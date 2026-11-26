#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bootstrap;
#[path = "support/build_info.rs"]
mod build_info;
#[path = "features/chat/mod.rs"]
mod chat;
#[path = "support/clock.rs"]
mod clock;
use campfire_networking::contact_model as contacts;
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
#[path = "adapters/platform/game_overlay.rs"]
mod game_overlay;
#[path = "adapters/platform/global_shortcuts/mod.rs"]
mod global_shortcuts;
#[path = "adapters/history/mod.rs"]
mod history;
#[path = "support/identifiers.rs"]
mod identifiers;
#[path = "support/localization.rs"]
mod localization;
#[path = "adapters/media/mod.rs"]
mod media;
#[cfg(test)]
#[path = "fixtures/network_video.rs"]
mod network_video_fixtures;
#[path = "adapters/networking/mod.rs"]
mod networking;
#[cfg(test)]
#[path = "fixtures/networking.rs"]
mod networking_fixtures;
#[path = "features/notification_sounds.rs"]
mod notification_sounds;
#[cfg(test)]
#[path = "fixtures/parser_mutations.rs"]
mod parser_mutations;
#[path = "adapters/portable_update/mod.rs"]
mod portable_update;
#[cfg(all(test, windows))]
use campfire_networking::process_resources;
#[path = "adapters/profile/profile_backup.rs"]
mod profile_backup;
#[path = "adapters/profile/profile_import.rs"]
mod profile_import;
use campfire_infrastructure::profile_keys;
#[cfg(all(test, windows))]
#[path = "fixtures/network_profile_restore.rs"]
mod network_profile_restore;
#[cfg(all(test, windows))]
#[path = "fixtures/profile_keys.rs"]
mod profile_key_fixtures;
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
#[cfg(all(test, windows))]
use campfire_networking::voice_timing_fixture;

#[cfg(test)]
use campfire_domain::calls as call_states;
use campfire_domain::voice_channels;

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
