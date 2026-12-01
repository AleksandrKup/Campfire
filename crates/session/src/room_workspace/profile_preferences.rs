use super::{Controller, DesktopRoomWorkspace, Intent};
use campfire_application::{
    profile::{
        Preferences, SaveError, Workspace, game_activity,
        preferences::{CallControlsPreferences, InterfacePreferences},
        status,
    },
    session::QueueUnavailable,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::profile_edit::{self, Edit};
pub use crate::profile_edit::{
    game_activity_preferences, interface_preferences, status_preferences,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Identity,
    Interface,
    CallControls,
    Status,
    GameActivity,
}

impl Kind {
    fn of(edit: &Edit) -> Kind {
        match edit {
            Edit::Identity(_) => Self::Identity,
            Edit::Interface(_) => Self::Interface,
            Edit::CallControls(_) => Self::CallControls,
            Edit::Status(_) => Self::Status,
            Edit::GameActivity(_) => Self::GameActivity,
        }
    }
}

pub(super) struct Pending {
    kind: Kind,
    result: Receiver<Result<(), SaveError>>,
}

impl DesktopRoomWorkspace {
    fn submit_profile_edit(&mut self, edit: Edit) -> Result<(), QueueUnavailable> {
        if self.preferences_save.is_some() {
            return Err(QueueUnavailable::Full);
        }
        let kind = Kind::of(&edit);
        let (complete, result) = mpsc::sync_channel(1);
        self.queue(Intent::SavePreferences { edit, complete })?;
        self.preferences_save = Some(Pending { kind, result });
        Ok(())
    }

    fn poll_profile_edit(&mut self, kind: Kind) -> Option<Result<(), SaveError>> {
        let pending = self
            .preferences_save
            .as_ref()
            .filter(|pending| pending.kind == kind)?;
        let result = match pending.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(SaveError::WorkspaceClosed),
        };
        self.preferences_save = None;
        Some(result)
    }
}

impl Workspace for DesktopRoomWorkspace {
    fn save_preferences(&mut self, preferences: Preferences) -> Result<(), QueueUnavailable> {
        self.submit_profile_edit(Edit::Identity(preferences))
    }

    fn poll_preferences_save(&mut self) -> Option<Result<(), SaveError>> {
        self.poll_profile_edit(Kind::Identity)
    }

    fn save_interface_preferences(
        &mut self,
        preferences: InterfacePreferences,
    ) -> Result<(), QueueUnavailable> {
        self.submit_profile_edit(Edit::Interface(preferences))
    }

    fn poll_interface_preferences_save(&mut self) -> Option<Result<(), SaveError>> {
        self.poll_profile_edit(Kind::Interface)
    }

    fn save_call_controls(
        &mut self,
        preferences: CallControlsPreferences,
    ) -> Result<(), QueueUnavailable> {
        self.submit_profile_edit(Edit::CallControls(preferences))
    }

    fn poll_call_controls_save(&mut self) -> Option<Result<(), SaveError>> {
        self.poll_profile_edit(Kind::CallControls)
    }

    fn save_status(&mut self, preferences: status::Preferences) -> Result<(), QueueUnavailable> {
        self.submit_profile_edit(Edit::Status(preferences))
    }

    fn poll_status_save(&mut self) -> Option<Result<(), SaveError>> {
        self.poll_profile_edit(Kind::Status)
    }

    fn save_game_activity(
        &mut self,
        preferences: game_activity::Preferences,
    ) -> Result<(), QueueUnavailable> {
        self.submit_profile_edit(Edit::GameActivity(preferences))
    }

    fn poll_game_activity_save(&mut self) -> Option<Result<(), SaveError>> {
        self.poll_profile_edit(Kind::GameActivity)
    }
}

impl Controller {
    pub(super) fn save_profile_edit(&mut self, edit: Edit) -> Result<(), SaveError> {
        let effect = profile_edit::persist(&self.paths.settings, &mut self.settings, edit)
            .map_err(|error| {
                eprintln!("profile settings: {error:#}");
                SaveError::Persist
            })?;
        if effect.language_updated {
            self.copy.select_language(&self.settings.interface_language);
            if let Some(room) = &mut self.room {
                room.voice.set_talk_label(self.copy.talk_shortcut_label());
            }
        }
        if effect.publish_profile {
            self.publish_profile_change();
        }
        Ok(())
    }

    pub(super) fn publish_profile_change(&mut self) {
        self.contact_profile_pending = true;
        if let Some(room) = &mut self.room {
            room.room_name_pending = true;
        }
    }
}
