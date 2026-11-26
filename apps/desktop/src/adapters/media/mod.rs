#[cfg(test)]
#[path = "../../fixtures/audio/mod.rs"]
mod audio;
pub(crate) mod codec_process;
#[cfg(windows)]
mod d3d11_video;
pub(crate) mod desktop_audio;
pub(crate) mod device_catalog;
#[cfg(test)]
mod image_preview;
pub(crate) mod live_video;
#[cfg(not(test))]
pub(crate) use campfire_media::{screen, video};

#[cfg(test)]
include!("fixture_cases.rs");

#[cfg(test)]
pub(crate) fn install_fixture_host() {
    campfire_networking::test_support::install(
        crate::storage::initialize,
        crate::validate_ui_fixture_directory,
    );
}
