use super::{Controller, DesktopRoomWorkspace, Intent};
use crate::localization::tr;
use campfire_application::{
    profile::avatar_settings::{Error, Request, Update, Workspace},
    session::QueueUnavailable,
};
use campfire_infrastructure::{
    profile_avatar::ProfileAvatar,
    storage::{JsonSaveOutcome, save_json_with_outcome},
};
use std::{
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
};

pub(super) type PendingResult = Receiver<Result<Update, Error>>;
pub(super) type Completion = SyncSender<Result<Update, Error>>;

pub(super) struct Picker {
    image: Receiver<Result<Option<ProfileAvatar>, Error>>,
    complete: Completion,
}

impl Workspace for DesktopRoomWorkspace {
    fn request_avatar(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        if self.avatar_result.is_some() {
            return Err(QueueUnavailable::Full);
        }
        let (complete, result) = mpsc::sync_channel(1);
        self.queue(Intent::Avatar { request, complete })?;
        self.avatar_result = Some(result);
        Ok(())
    }

    fn poll_avatar(&mut self) -> Option<Result<Update, Error>> {
        let result = match self.avatar_result.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(Error::WorkspaceClosed),
        };
        self.avatar_result = None;
        Some(result)
    }
}

impl Controller {
    pub(super) fn apply_avatar_request(&mut self, request: Request, complete: Completion) {
        if request == Request::Remove {
            let _ = complete.try_send(self.persist_avatar(None));
            return;
        }

        let (selected, image) = mpsc::sync_channel(1);
        let title = tr!(choose_a_campfire_avatar);
        let filter = tr!(png_and_jpeg_images);
        // The picker and image decoding can block. Only the profile worker
        // commits a selected image, using the current settings at that moment.
        match thread::Builder::new()
            .name("campfire-avatar-picker".into())
            .spawn(move || {
                let result = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter(filter, &["png", "jpg", "jpeg"])
                    .pick_file()
                    .as_deref()
                    .map(ProfileAvatar::import)
                    .transpose()
                    .map_err(|error| {
                        eprintln!("profile avatar import: {error:#}");
                        Error::InvalidImage
                    });
                let _ = selected.try_send(result);
            }) {
            Ok(_) => self.avatar_picker = Some(Picker { image, complete }),
            Err(error) => {
                eprintln!("profile avatar picker: {error}");
                let _ = complete.try_send(Err(Error::OpenPicker));
            }
        }
    }

    pub(super) fn poll_avatar_picker(&mut self) {
        let Some(picker) = &self.avatar_picker else {
            return;
        };
        let selected = match picker.image.try_recv() {
            Ok(selected) => selected,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::Interrupted),
        };
        if let Some(picker) = self.avatar_picker.take() {
            let result = match selected {
                Ok(Some(avatar)) => self.persist_avatar(Some(avatar)),
                Ok(None) => Ok(Update::Unchanged),
                Err(error) => Err(error),
            };
            let _ = picker.complete.try_send(result);
        }
    }

    fn persist_avatar(&mut self, avatar: Option<ProfileAvatar>) -> Result<Update, Error> {
        if self.settings.avatar == avatar {
            return Ok(Update::Unchanged);
        }
        let display = avatar
            .as_ref()
            .map(|avatar| avatar.display_avatar().ok_or(Error::InvalidImage))
            .transpose()?;
        let previous_avatar = std::mem::replace(&mut self.settings.avatar, avatar);
        let dismissed = self.settings.avatar.is_none();
        let previous_dismissed =
            std::mem::replace(&mut self.settings.steam_avatar_dismissed, dismissed);
        let backup_warning = match save_json_with_outcome(
            &self.paths.settings.join("settings.json"),
            &self.settings,
        ) {
            Ok(JsonSaveOutcome::Saved) => false,
            Ok(JsonSaveOutcome::BackupRefreshFailed(error)) => {
                eprintln!("profile avatar backup: {error:#}");
                true
            }
            Err(error) => {
                self.settings.avatar = previous_avatar;
                self.settings.steam_avatar_dismissed = previous_dismissed;
                eprintln!("profile avatar: {error:#}");
                return Err(Error::Persist);
            }
        };

        self.local_avatar.clone_from(&display);
        self.contact_profile_pending = true;
        if let Some(room) = &mut self.room {
            room.publish_avatar = true;
        }
        self.send_room_participants();
        Ok(Update::Changed {
            avatar: display,
            backup_warning,
        })
    }
}
