use super::{Command, Controller, InvitationLifetime, RoomEvent, Session};
use campfire_application::room::management::{
    Error, Lifetime, MemberAccess, Organizer, Request, Snapshot,
};

#[derive(Default)]
pub(super) struct Policy {
    pub revoked: Vec<MemberAccess>,
    pub organizers: Vec<Organizer>,
}

impl Session {
    pub(super) fn policy_snapshot(&self, settings: &super::Settings) -> Option<Snapshot> {
        let invite = self.invite.as_ref()?;
        let owner = invite.host.id.to_string() == self.own_id;
        let organizer = self.policy.organizers.iter().any(|entry| {
            entry.member == self.own_id
                && entry.may_admit
                && entry.expires_at > crate::clock::timestamp()
        });
        Some(Snapshot {
            session: self.connection.identity(),
            owner,
            private_call: self.private_call,
            may_prepare_invitation: !self.private_call
                && (invite.validity.automatic_admission() || owner || organizer),
            mapping_pending: self.mapping_pending,
            invitation_expires_at: invite.validity.expires_at,
            nickname: self
                .room
                .as_ref()
                .filter(|room| !room.private_call)
                .and_then(|room| settings.room_nicknames.get(&room.id))
                .cloned()
                .unwrap_or_default(),
            revoked: self.policy.revoked.clone(),
            organizers: self.policy.organizers.clone(),
        })
    }
}

impl Controller {
    pub(super) fn manage_room(
        &mut self,
        identity: campfire_application::session::SessionId,
        request: Request,
    ) {
        let result = match request {
            Request::SetNickname(nickname) => self.set_room_nickname(identity, nickname),
            request => self.apply_management(identity, request),
        };
        if let Err(error) = result {
            self.output.send(RoomEvent::ManagementFailed(error));
        }
    }

    fn set_room_nickname(
        &mut self,
        identity: campfire_application::session::SessionId,
        nickname: String,
    ) -> Result<(), Error> {
        let session = self
            .room
            .as_mut()
            .filter(|session| session.connection.identity() == identity)
            .ok_or(Error::RoomChanged)?;
        let room = session
            .room
            .as_ref()
            .filter(|room| !room.private_call)
            .ok_or(Error::Permission)?;
        let room_id = room.id.clone();
        let nickname = if nickname.trim().is_empty() {
            None
        } else {
            Some(
                campfire_networking::contact_model::normalized_display_name(&nickname)
                    .ok_or(Error::InvalidNickname)?,
            )
        };
        let names = &mut self.settings.room_nicknames;
        if names.get(&room_id) != nickname.as_ref() {
            let previous = names.remove(&room_id);
            if let Some(nickname) = nickname {
                names.insert(room_id.clone(), nickname);
            }
            if let Err(error) =
                super::profile_settings::persist_preferences(&self.paths.settings, &self.settings)
            {
                eprintln!("room nickname: {error:#}");
                self.settings.room_nicknames.remove(&room_id);
                if let Some(previous) = previous {
                    self.settings.room_nicknames.insert(room_id, previous);
                }
                return Err(Error::SaveNickname);
            }
            session.room_name_pending = true;
        }
        if let Some(snapshot) = session.policy_snapshot(&self.settings) {
            self.output.send(RoomEvent::Management(snapshot));
        }
        Ok(())
    }

    fn apply_management(
        &self,
        identity: campfire_application::session::SessionId,
        request: Request,
    ) -> Result<(), Error> {
        let active = self
            .room
            .as_ref()
            .filter(|session| session.room.is_some() && session.connection.identity() == identity)
            .ok_or(Error::RoomChanged)?;
        let policy = active
            .policy_snapshot(&self.settings)
            .ok_or(Error::RoomChanged)?;
        let invitation = active.invite.as_ref().ok_or(Error::InvitationUnavailable)?;
        let valid_invitation =
            !policy.mapping_pending && policy.invitation_expires_at > crate::clock::timestamp();
        let member_id = |member: String| {
            let member: campfire_networking::identity::EndpointId =
                member.trim().parse().map_err(|_| Error::InvalidMember)?;
            if member.to_string() == active.own_id {
                return Err(Error::InvalidMember);
            }
            Ok(member)
        };
        let command = match request {
            Request::CopyInvitation if valid_invitation && !policy.private_call => {
                let invitation = invitation
                    .export_with_participants(active.members.iter().map(|member| &member.address))
                    .map_err(|_| Error::InvitationUnavailable)?;
                self.output.send(RoomEvent::InvitationCopied(invitation));
                return Ok(());
            }
            Request::CopyInvitation => return Err(Error::InvitationUnavailable),
            Request::CreateInvitation(lifetime) if policy.owner && !policy.private_call => {
                Command::CreateInvitation(match lifetime {
                    Lifetime::OneHour => InvitationLifetime::OneHour,
                    Lifetime::OneDay => InvitationLifetime::OneDay,
                    Lifetime::SevenDays => InvitationLifetime::SevenDays,
                })
            }
            Request::PrepareInvitationHere if policy.may_prepare_invitation && valid_invitation => {
                Command::PrepareOrganizerInvitation
            }
            Request::SetAccess { member, revoked } if policy.owner && !policy.private_call => {
                Command::SetMemberAccess {
                    member: member_id(member)?,
                    revoked,
                }
            }
            Request::SetOrganizer { member, may_admit } if policy.owner && !policy.private_call => {
                Command::SetAdmissionDelegation {
                    member: member_id(member)?,
                    may_admit,
                }
            }
            _ => return Err(Error::Permission),
        };
        active
            .connection
            .commands()
            .try_send(command)
            .map_err(|_| Error::Queue)
    }
}
