use super::{
    Controller, Session, WorkspaceVoice, avatars, chat_actions, files, pending_admission,
    screen_share,
};
use crate::{
    profile_settings, profile_settings::SavedRoom, profile_settings::Settings, storage::DataPaths,
};
use campfire_application::{
    room::RoomError, room::RoomEvent, room::RoomRequest, room::notice::Notice,
    session::QueueUnavailable,
};
use campfire_networking::room::{Invite, RoomContinuation, RoomStorage};

impl Controller {
    pub(super) fn open(&mut self, request: RoomRequest) -> Result<(), RoomError> {
        self.open_with_continuation(request, None)
    }

    pub(super) fn open_with_continuation(
        &mut self,
        request: RoomRequest,
        resume: Option<RoomContinuation>,
    ) -> Result<(), RoomError> {
        if self.updates.installing() {
            return Err(RoomError::Queue(QueueUnavailable::Closed));
        }
        let entry = crate::room_entry::resolve(request, &self.settings.rooms)?;
        if let Some(invite) = entry
            .invitation
            .as_ref()
            .filter(|invite| pending_admission::may_wait(invite))
        {
            let id = invite.room_id();
            self.remember_pending_admission(id, invite);
        } else {
            self.clear_pending_admission();
        }
        self.cancel_calls();
        self.open_session(entry.invitation, entry.name, None, resume);
        Ok(())
    }

    pub(super) fn open_session(
        &mut self,
        invite: Option<Invite>,
        name: Option<String>,
        members: Option<std::collections::BTreeSet<campfire_networking::identity::EndpointId>>,
        resume: Option<RoomContinuation>,
    ) {
        self.prepare_retention_room_transition();
        self.cancel_share_preview();
        self.retire_room();
        let private_call =
            members.is_some() || invite.as_ref().is_some_and(Invite::is_private_call);
        let room_id = invite.as_ref().map(Invite::room_id);
        let connection = self.contacts.open_room(
            self.paths.settings.clone(),
            self.settings.room_display_name(room_id.as_deref()),
            invite,
            self.endpoint_mode,
            members,
            RoomStorage {
                previous_writes: room_id
                    .as_deref()
                    .and_then(|id| self.retired_writes.wait_for(id)),
                resume,
                history: Some(self.history.clone()),
                attachments: self.attachment_files.clone(),
                identity_store: self.identity_store.clone(),
            },
        );
        *self.history_activity.backlog.lock().unwrap() = Some(connection.chat_backlog());
        self.room = Some(Session {
            opening_room_id: room_id,
            resume_voice: None,
            connection,
            name,
            private_call,
            invite: None,
            mapping_pending: false,
            policy: Default::default(),
            timeline: Default::default(),
            quality: Default::default(),
            room: None,
            terminal_failure: None,
            own_id: String::new(),
            members: Vec::new(),
            avatars: avatars::RemoteAvatars::default(),
            publish_avatar: self.settings.avatar.is_some(),
            friend_deliveries: Default::default(),
            index: Default::default(),
            history_available: false,
            publish_invitation: false,
            transfers: files::Transfers::default(),
            shared_pins: Vec::new(),
            pending_send: None,
            message_changes: chat_actions::Changes::default(),
            reactions: crate::chat::reactions::ReactionState::default(),
            voice: WorkspaceVoice::with_idle_state(
                self.idle_voice,
                self.ui.talk_input(self.copy.talk_shortcut_label()),
            ),
            sharing: screen_share::Session::new(self.media.room_media()),
            published_voice: None,
            room_name_pending: false,
        });
        self.send_management_snapshot();
        self.output.send(RoomEvent::Status(Notice::Connecting));
    }
}

pub(super) struct RememberedInvitation {
    pub(super) code: Option<String>,
    pub(super) error: Option<Notice>,
}

pub(super) fn remember_invitation(
    paths: &DataPaths,
    settings: &mut Settings,
    invite: &Invite,
) -> RememberedInvitation {
    let code = match invite.encode() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("room invitation encoding: {error:#}");
            return RememberedInvitation {
                code: None,
                error: Some(Notice::InvitationEncodeFailed),
            };
        }
    };
    SavedRoom {
        id: invite.room_id(),
        name: invite.name.clone(),
        invite: code.clone(),
    }
    .remember(&mut settings.rooms, &mut settings.last_invite);
    let error = profile_settings::save(&paths.settings, settings)
        .err()
        .map(|error| {
            eprintln!("save room invitation: {error:#}");
            Notice::SettingsSaveFailed
        });
    RememberedInvitation {
        code: Some(code),
        error,
    }
}
