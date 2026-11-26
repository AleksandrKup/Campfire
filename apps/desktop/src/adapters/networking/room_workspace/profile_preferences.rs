use super::{Controller, DesktopRoomWorkspace, Intent, Settings, profile_settings};
use campfire_application::{
    profile::{
        Preferences, SaveError, Workspace,
        preferences::{CallControlsPreferences, InterfacePreferences},
        status,
    },
    session::QueueUnavailable,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) enum Edit {
    Identity(Preferences),
    Interface(InterfacePreferences),
    CallControls(CallControlsPreferences),
    Status(status::Preferences),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Identity,
    Interface,
    CallControls,
    Status,
}

impl Edit {
    fn kind(&self) -> Kind {
        match self {
            Self::Identity(_) => Kind::Identity,
            Self::Interface(_) => Kind::Interface,
            Self::CallControls(_) => Kind::CallControls,
            Self::Status(_) => Kind::Status,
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
        let kind = edit.kind();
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
}

pub(crate) fn interface_preferences(settings: &Settings) -> InterfacePreferences {
    InterfacePreferences {
        appearance: settings.appearance,
        scale: settings.interface_scale,
        chat_density: settings.chat_density,
        close_to_tray: settings.close_to_tray,
    }
}

pub(crate) fn status_preferences(settings: &Settings) -> status::Preferences {
    status::Preferences {
        mode: settings.profile_presence.mode,
        text: settings.profile_presence.status.clone(),
    }
}

fn assign_interface(settings: &mut Settings, preferences: InterfacePreferences) {
    settings.appearance = preferences.appearance;
    settings.interface_scale = preferences.scale;
    settings.chat_density = preferences.chat_density;
    settings.close_to_tray = preferences.close_to_tray;
}

impl Controller {
    pub(super) fn save_profile_edit(&mut self, edit: Edit) -> Result<(), SaveError> {
        self.persist_profile_edit(edit).map_err(|error| {
            eprintln!("profile settings: {error:#}");
            SaveError::Persist
        })
    }

    fn persist_profile_edit(&mut self, edit: Edit) -> anyhow::Result<()> {
        let directory = &self.paths.settings;
        let settings = &mut self.settings;
        match edit {
            Edit::Identity(preferences) => {
                let renamed = profile_settings::save_preferences(directory, settings, preferences)?;
                crate::localization::select(&settings.interface_language);
                if renamed {
                    self.publish_profile_change();
                }
            }
            Edit::Interface(mut preferences) => {
                preferences.scale.normalize();
                let previous = interface_preferences(settings);
                assign_interface(settings, preferences);
                if let Err(error) = profile_settings::persist_preferences(directory, settings) {
                    assign_interface(settings, previous);
                    return Err(error);
                }
            }
            Edit::CallControls(preferences) => {
                let previous_overlay =
                    std::mem::replace(&mut settings.game_overlay, preferences.overlay.normalized());
                let previous_shortcuts =
                    std::mem::replace(&mut settings.global_shortcuts, preferences.shortcuts);
                let previous_chat =
                    std::mem::replace(&mut settings.show_call_chat, preferences.show_call_chat);
                if let Err(error) = profile_settings::persist_preferences(directory, settings) {
                    settings.game_overlay = previous_overlay;
                    settings.global_shortcuts = previous_shortcuts;
                    settings.show_call_chat = previous_chat;
                    return Err(error);
                }
            }
            Edit::Status(preferences) => {
                let old_mode =
                    std::mem::replace(&mut settings.profile_presence.mode, preferences.mode);
                let text = status::normalize_text(&preferences.text);
                let old_text = std::mem::replace(&mut settings.profile_presence.status, text);
                if let Err(error) = profile_settings::persist_preferences(directory, settings) {
                    settings.profile_presence.mode = old_mode;
                    settings.profile_presence.status = old_text;
                    return Err(error);
                }
                self.publish_profile_change();
            }
        }
        Ok(())
    }

    fn publish_profile_change(&mut self) {
        self.contact_profile_pending = true;
        if let Some(room) = &mut self.room {
            room.room_name_pending = true;
        }
    }
}
