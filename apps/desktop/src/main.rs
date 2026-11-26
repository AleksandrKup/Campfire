#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bootstrap;
#[path = "support/build_info.rs"]
mod build_info;
#[cfg(test)]
#[path = "features/chat/mod.rs"]
mod chat;
#[cfg(test)]
#[path = "support/clock.rs"]
mod clock;
#[cfg(windows)]
#[path = "adapters/platform/desktop_integration/mod.rs"]
mod desktop_integration;
#[cfg(target_os = "linux")]
#[path = "adapters/platform/desktop_integration/linux.rs"]
mod desktop_integration;
#[cfg(test)]
#[path = "support/diagnostics.rs"]
mod diagnostics;
#[cfg(test)]
#[path = "fixtures/contact_requests.rs"]
mod friend_request_fixtures;
#[cfg(test)]
#[path = "fixtures/game_activity.rs"]
mod game_activity_fixtures;
#[path = "adapters/platform/game_overlay.rs"]
mod game_overlay;
#[path = "adapters/platform/global_shortcuts/mod.rs"]
mod global_shortcuts;
#[path = "adapters/history/mod.rs"]
mod history;
#[cfg(test)]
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
#[cfg(test)]
#[path = "features/notification_sounds.rs"]
mod notification_sounds;
#[cfg(test)]
#[path = "fixtures/parser_mutations.rs"]
mod parser_mutations;
#[path = "adapters/portable_update/mod.rs"]
mod portable_update;
#[cfg(all(test, windows))]
use campfire_networking::process_resources;
#[cfg(test)]
use campfire_session::profile_backup;
#[cfg(test)]
#[path = "fixtures/profile/profile_backup.rs"]
mod profile_backup_fixtures;
use campfire_session::profile_import;
#[cfg(test)]
#[path = "fixtures/profile/profile_import.rs"]
mod profile_import_fixtures;
use campfire_infrastructure::profile_keys;
#[cfg(all(test, windows))]
#[path = "fixtures/network_profile_restore.rs"]
mod network_profile_restore;
#[cfg(all(test, windows))]
#[path = "fixtures/profile_keys.rs"]
mod profile_key_fixtures;
#[cfg(test)]
#[path = "features/profile_presence.rs"]
mod profile_presence;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Keep profile fields and accessors for media and contacts settings pending Iced controls"
    )
)]
use campfire_session::profile_settings;
#[cfg(test)]
#[path = "fixtures/profile/profile_settings.rs"]
mod profile_settings_fixtures;
#[cfg(test)]
#[path = "fixtures/steam.rs"]
mod steam_fixtures;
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
#[cfg(test)]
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

#[cfg(test)]
#[path = "fixtures/room_workspace.rs"]
mod room_workspace_fixtures;
