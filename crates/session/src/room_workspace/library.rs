use super::{Controller, Invite, RoomEvent, SaveError, Settings, profile_settings};
use campfire_application::room::library::{Changed, Layout, Preferences, Request};
use std::collections::HashSet;

pub fn preferences(settings: &Settings) -> Preferences {
    let mut widths = settings.panel_widths;
    widths.normalize();
    Preferences {
        room_filter: settings.room_filter,
        friend_filter: settings.friend_filter,
        favorite_rooms: settings.favorite_rooms.clone(),
        layout: Layout {
            channels: widths.channels.round() as u16,
            members: widths.members.round() as u16,
            show_members: settings.show_members,
        },
        favorite_friends: settings
            .friends
            .iter()
            .filter(|friend| {
                settings
                    .favorite_friends
                    .contains(&friend.address.id.to_string())
            })
            .map(|friend| *friend.address.id.as_bytes())
            .collect(),
    }
}

impl Controller {
    pub(super) fn leave_room(&mut self) {
        self.clear_pending_admission();
        self.cancel_calls();
        self.cancel_share_preview();
        self.retire_room();
        self.send_management_snapshot();
        self.output.send(RoomEvent::Left);
    }

    pub(super) fn change_library(&mut self, request: Request) {
        let result = persist(&self.paths.settings, &mut self.settings, request);
        if let Ok(change) = &result
            && let Some(removed) = &change.removed_room
            && self.room.as_ref().is_some_and(|session| {
                session
                    .room
                    .as_ref()
                    .is_some_and(|room| &room.id == removed)
                    || session
                        .invite
                        .as_ref()
                        .is_some_and(|invite| &invite.room_id() == removed)
            })
        {
            self.leave_room();
        }
        self.output.send(RoomEvent::Library(result.map_err(|error| {
            eprintln!("saved room and contact preferences: {error:#}");
            SaveError::Persist
        })));
    }
}

fn persist(
    directory: &std::path::Path,
    settings: &mut Settings,
    request: Request,
) -> anyhow::Result<Changed> {
    // Keep an undo for only the fields this operation owns. Other profile
    // fields, the archive and the room's authentication files are independent.
    let mut removed_room = None;
    let previous_room_filter = settings.room_filter;
    let previous_friend_filter = settings.friend_filter;
    let previous_widths = settings.panel_widths;
    let previous_show_members = settings.show_members;
    let mut room_favorite = None;
    let mut friend_favorite = None;
    let mut removed_entry = None;
    let mut previous_invite = None;
    let mut previous_pending = None;

    match request {
        Request::RoomFilter(filter) => settings.room_filter = filter,
        Request::FriendFilter(filter) => settings.friend_filter = filter,
        Request::SetLayout(layout) => {
            settings.panel_widths.channels = f32::from(layout.channels);
            settings.panel_widths.members = f32::from(layout.members);
            settings.panel_widths.normalize();
            settings.show_members = layout.show_members;
        }
        Request::ToggleRoomFavorite(room) => {
            anyhow::ensure!(
                settings.rooms.iter().any(|entry| entry.id == room),
                "missing room"
            );
            let was_favorite = toggle(&mut settings.favorite_rooms, &room);
            room_favorite = Some((room, was_favorite));
        }
        Request::ToggleFriendFavorite(contact) => {
            let friend = settings
                .friends
                .iter()
                .find(|friend| friend.address.id.as_bytes() == &contact)
                .ok_or_else(|| anyhow::anyhow!("missing friend"))?;
            let contact = friend.address.id.to_string();
            let was_favorite = toggle(&mut settings.favorite_friends, &contact);
            friend_favorite = Some((contact, was_favorite));
        }
        Request::RemoveRoom(room) => {
            let index = settings
                .rooms
                .iter()
                .position(|entry| entry.id == room)
                .ok_or_else(|| anyhow::anyhow!("missing room"))?;
            removed_entry = Some((index, settings.rooms.remove(index)));
            room_favorite = Some((room.clone(), settings.favorite_rooms.remove(&room)));
            if Invite::parse(&settings.last_invite).is_ok_and(|invite| invite.room_id() == room) {
                previous_invite = Some(std::mem::take(&mut settings.last_invite));
            }
            if settings.pending_room_admission.as_deref() == Some(&room) {
                previous_pending = settings.pending_room_admission.take();
            }
            removed_room = Some(room);
        }
    }
    if let Err(error) = profile_settings::persist_preferences(directory, settings) {
        settings.room_filter = previous_room_filter;
        settings.friend_filter = previous_friend_filter;
        settings.panel_widths = previous_widths;
        settings.show_members = previous_show_members;
        restore_favorite(&mut settings.favorite_rooms, room_favorite);
        restore_favorite(&mut settings.favorite_friends, friend_favorite);
        if let Some((index, entry)) = removed_entry {
            settings.rooms.insert(index, entry);
        }
        if let Some(invite) = previous_invite {
            settings.last_invite = invite;
        }
        if previous_pending.is_some() {
            settings.pending_room_admission = previous_pending;
        }
        return Err(error);
    }
    Ok(Changed {
        preferences: preferences(settings),
        removed_room,
    })
}

fn toggle(favorites: &mut HashSet<String>, id: &str) -> bool {
    let was_favorite = favorites.remove(id);
    if !was_favorite {
        favorites.insert(id.to_owned());
    }
    was_favorite
}

fn restore_favorite(favorites: &mut HashSet<String>, change: Option<(String, bool)>) {
    if let Some((id, was_favorite)) = change {
        if was_favorite {
            favorites.insert(id);
        } else {
            favorites.remove(&id);
        }
    }
}
