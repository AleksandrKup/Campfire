//! Integration scenarios run from the permanent Campfire fixture executable.

mod build_info;
mod chat;
#[path = "contact_requests.rs"]
mod friend_request_fixtures;
#[path = "game_activity.rs"]
mod game_activity_fixtures;
mod history;
mod media;
#[path = "network_video.rs"]
mod network_video_fixtures;
#[path = "networking.rs"]
mod networking_fixtures;
mod parser_mutations;
mod portable_update;
#[path = "profile/profile_backup.rs"]
mod profile_backup_fixtures;
#[path = "profile/profile_import.rs"]
mod profile_import_fixtures;
#[path = "profile/profile_settings.rs"]
mod profile_settings_fixtures;
#[path = "room_workspace.rs"]
mod room_workspace_fixtures;
#[path = "steam.rs"]
mod steam_fixtures;
mod storage_usage;

#[cfg(windows)]
mod network_profile_restore;
#[cfg(windows)]
#[path = "profile_keys.rs"]
mod profile_key_fixtures;
#[cfg(windows)]
mod voice_probe;

#[cfg(windows)]
use campfire_domain::voice_channels;
#[cfg(windows)]
use campfire_infrastructure::profile_keys;
use campfire_infrastructure::storage::validate_ui_fixture_directory;
#[cfg(windows)]
use campfire_networking::{process_resources, voice_timing_fixture};
use campfire_session::{profile_backup, profile_import, profile_settings};

mod storage {
    pub(super) use campfire_infrastructure::storage::DataPaths;
    use campfire_infrastructure::storage::{
        self, initialize_fixture, validate_ui_fixture_directory,
    };
    #[cfg(windows)]
    pub(super) use campfire_infrastructure::storage::{save_json, write_atomically};

    pub(super) fn install_fixture_host() {
        campfire_networking::test_support::install(
            initialize_fixture,
            validate_ui_fixture_directory,
        );
    }

    pub(super) fn initialize() -> std::io::Result<DataPaths> {
        install_fixture_host();
        initialize_fixture()
    }

    pub(super) fn test_fixture_root() -> std::path::PathBuf {
        install_fixture_host();
        storage::test_fixture_root()
    }
}
