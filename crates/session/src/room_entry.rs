//! Resolve a room request before disturbing the current call or room.
use campfire_application::room::{RoomError, RoomRequest, SavedRoom};
use campfire_networking::room::Invite;

pub struct RoomEntry {
    pub invitation: Option<Invite>,
    pub name: Option<String>,
}

pub fn resolve(request: RoomRequest, saved_rooms: &[SavedRoom]) -> Result<RoomEntry, RoomError> {
    let parse_invite = |code: &str| -> Result<Invite, RoomError> {
        let invitation = Invite::parse(code).map_err(RoomError::InvalidInvitation)?;
        if invitation.is_private_call() {
            return Err(RoomError::PrivateInvitation);
        }
        Ok(invitation)
    };
    let (invitation, name) = match request {
        RoomRequest::Create(name) => {
            let name: String = name.trim().chars().take(60).collect();
            if name.is_empty() {
                return Err(RoomError::InvalidTitle);
            }
            (None, Some(name))
        }
        RoomRequest::Join(code) => (Some(parse_invite(&code)?), None),
        RoomRequest::Saved(id) => {
            let saved = saved_rooms
                .iter()
                .find(|saved| saved.id == id)
                .ok_or(RoomError::MissingSavedRoom)?;
            (Some(parse_invite(&saved.invite)?), Some(saved.name.clone()))
        }
    };
    Ok(RoomEntry { invitation, name })
}
