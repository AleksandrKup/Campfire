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
    pub(super) fn policy_snapshot(&self) -> Option<Snapshot> {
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
        if let Err(error) = self.apply_management(identity, request) {
            self.output.send(RoomEvent::ManagementFailed(error));
        }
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
        let policy = active.policy_snapshot().ok_or(Error::RoomChanged)?;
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
