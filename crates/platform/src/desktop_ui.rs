//! Native file pickers and push-to-talk input for the room session.
mod clipboard;
use crate::global_shortcuts::TalkInput;
use campfire_application::desktop as platform;
use campfire_application::profile::preferences::TalkShortcut;
use std::path::{Path, PathBuf};

pub struct DesktopUi;

impl platform::DesktopUi for DesktopUi {
    fn steam_name(&self) -> Option<String> {
        campfire_infrastructure::steam::local_profile(false).map(|profile| profile.nickname)
    }
    fn pick_game(
        &self,
        title: &str,
        #[cfg_attr(not(windows), allow(unused_variables))] executable_label: &str,
    ) -> Option<PathBuf> {
        let dialog = rfd::FileDialog::new().set_title(title);
        #[cfg(windows)]
        let dialog = dialog.add_filter(executable_label, &["exe"]);
        dialog.pick_file()
    }

    fn talk_input(&self, label: &'static str) -> Box<dyn platform::TalkInput> {
        Box::new(TalkInput::new(label))
    }

    fn pick_update(&self, label: &str, extension: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .add_filter(label, &[extension])
            .pick_file()
    }

    fn pick_attachments(&self, title: &str) -> Vec<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .pick_files()
            .unwrap_or_default()
    }

    fn clipboard_image(
        &self,
    ) -> Result<Option<std::sync::Arc<[u8]>>, platform::ClipboardImageError> {
        clipboard::read_image()
    }

    fn pick_avatar(&self, title: &str, filter: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .add_filter(filter, &["png", "jpg", "jpeg"])
            .pick_file()
    }

    fn pick_backup(&self, directory: &Path, title: &str, filter: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .set_directory(directory)
            .add_filter(filter, &["age"])
            .pick_file()
    }
}

impl platform::TalkInput for TalkInput {
    fn pressed(&mut self, shortcut: TalkShortcut) -> bool {
        Self::pressed(self, shortcut)
    }
    fn release(&mut self) {
        Self::release(self);
    }
    fn set_label(&mut self, label: &'static str) {
        Self::set_label(self, label);
    }
}

/// Shows a startup failure before the Iced event loop is available.
pub fn show_startup_error(title: &str, message: &str) {
    let _ = rfd::MessageDialog::new()
        .set_title(title)
        .set_description(message)
        .set_level(rfd::MessageLevel::Error)
        .show();
}
