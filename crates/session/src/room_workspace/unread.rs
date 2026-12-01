use super::{Controller, Session, Settings, chat_actions, profile_settings};
use campfire_application::{
    chat::unread::{Channel, Room},
    room::{RoomEvent, TextChannel},
};
use std::time::{Duration, Instant};

pub fn saved(settings: &Settings) -> Vec<Room> {
    settings
        .rooms
        .iter()
        .map(|room| snapshot(settings, &room.id))
        .collect()
}

pub(super) fn snapshot(settings: &Settings, room: &str) -> Room {
    Room {
        id: room.to_owned(),
        channels: TextChannel::ALL.map(|channel| {
            let scope = channel.scope(room);
            Channel {
                count: settings.read_markers.count(&scope),
                first: settings
                    .read_markers
                    .first(&scope)
                    .map(chat_actions::target),
            }
        }),
    }
}

pub(super) fn reconcile(settings: &mut Settings, session: &Session, room: &str) -> bool {
    let mut changed = false;
    for channel in TextChannel::ALL {
        changed |= reconcile_channel(settings, session, room, channel);
    }
    changed
}

pub(super) fn reconcile_channel(
    settings: &mut Settings,
    session: &Session,
    room: &str,
    channel: TextChannel,
) -> bool {
    settings.read_markers.reconcile_index(
        &channel.scope(room),
        session
            .index
            .rows(channel)
            .iter()
            .map(|row| (&row.key, row.key.author() != session.own_id && !row.deleted)),
    )
}

pub(super) fn schedule(pending: &mut Option<Instant>) {
    pending.get_or_insert_with(|| Instant::now() + Duration::from_millis(500));
}

impl Controller {
    pub(super) fn mark_read(&mut self, room: String, channel: Option<TextChannel>) {
        if !self.settings.rooms.iter().any(|saved| saved.id == room) {
            return;
        }
        let session = self.room.as_ref().filter(|session| {
            session.room.as_ref().is_some_and(|active| {
                active.id == room && !active.private_call && session.history_available
            })
        });
        for selected in TextChannel::ALL {
            if channel.is_some_and(|channel| channel != selected) {
                continue;
            }
            let scope = selected.scope(&room);
            let changed = if let Some(session) = session {
                let cursor = session
                    .index
                    .rows(selected)
                    .last()
                    .map(|row| row.key.clone());
                self.settings.read_markers.read_through(&scope, cursor)
            } else {
                self.settings.read_markers.read_unloaded(&scope)
            };
            if changed {
                schedule(&mut self.unread_pending);
            }
        }
        self.output
            .send(RoomEvent::Unread(snapshot(&self.settings, &room)));
    }

    pub(super) fn persist_unread(&mut self, closing: bool) {
        if self
            .unread_pending
            .is_none_or(|due| !closing && Instant::now() < due)
        {
            return;
        }
        match profile_settings::persist_preferences(&self.paths.settings, &self.settings) {
            Ok(()) => self.unread_pending = None,
            Err(error) => {
                eprintln!("chat read markers: {error:#}");
                self.unread_pending = Some(Instant::now() + Duration::from_secs(5));
            }
        }
    }
}
