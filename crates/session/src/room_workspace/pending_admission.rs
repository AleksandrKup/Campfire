use super::{Controller, Invite, RoomEvent, RoomRequest, profile_settings, remember_invitation};
use campfire_application::room::notice::Notice;

pub(super) fn may_wait(invite: &Invite) -> bool {
    !invite.is_private_call()
        && invite.validity.automatic_admission()
        && invite.validity.expires_at > crate::clock::timestamp()
}

impl Controller {
    pub(super) fn remember_pending_admission(&mut self, id: String, invite: &Invite) {
        let saved = self.settings.rooms.iter().any(|room| room.id == id);
        if self.settings.pending_room_admission.as_ref() == Some(&id) && saved {
            return;
        }
        self.settings.pending_room_admission = Some(id);
        if saved {
            self.persist_pending_admission();
        } else if let Some(error) =
            remember_invitation(&self.paths, &mut self.settings, invite).error
        {
            self.output.send(RoomEvent::Status(error));
        }
    }

    pub(super) fn resume_pending_admission(&mut self) {
        let Some(id) = self.settings.pending_room_admission.clone() else {
            return;
        };
        let valid = self.settings.rooms.iter().any(|room| {
            room.id == id
                && Invite::parse(&room.invite)
                    .is_ok_and(|invite| invite.room_id() == id && may_wait(&invite))
        });
        if !valid {
            self.clear_pending_admission();
            return;
        }
        self.output.send(RoomEvent::ResumingAdmission);
        if let Err(error) = self.open(RoomRequest::Saved(id)) {
            self.output.send(RoomEvent::OpenFailed(error));
        }
    }

    pub(super) fn clear_pending_admission(&mut self) {
        if self.settings.pending_room_admission.take().is_none() {
            return;
        }
        self.persist_pending_admission();
    }

    fn persist_pending_admission(&self) {
        if let Err(error) =
            profile_settings::persist_preferences(&self.paths.settings, &self.settings)
        {
            eprintln!("pending room admission: {error:#}");
            self.output
                .send(RoomEvent::Status(Notice::SettingsSaveFailed));
        }
    }
}
