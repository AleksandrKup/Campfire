use super::{Controller, RoomEvent};
use crate::profile_settings::persist_preferences;
use campfire_application::{
    calls::Event as CallEvent,
    room::layout::{Change, Error, Event, Request},
    session::SessionId,
};

impl Controller {
    pub(super) fn apply_call_layout(&mut self, request: Request) {
        let result = match request {
            Request::Room { session, change } => self.edit_call_layout(session, change),
            Request::SetStreamsOnly(enabled) => self.set_call_streams_only(enabled),
        };
        let event = result.unwrap_or_else(Event::Failed);
        self.output.send(RoomEvent::Call(CallEvent::Layout(event)));
    }

    fn edit_call_layout(&mut self, session: SessionId, change: Change) -> Result<Event, Error> {
        let room = self
            .room
            .as_mut()
            .and_then(|session| session.room.as_mut())
            .filter(|room| room.session_id == session)
            .ok_or(Error::RoomUnavailable)?;
        let reset = matches!(change, Change::Reset);
        let mut layout = room.call_layout.clone();
        layout.apply(change)?;
        if !room.private_call && layout != room.call_layout {
            let previous = if reset {
                self.settings.call_layouts.remove(&room.id)
            } else {
                self.settings
                    .call_layouts
                    .insert(room.id.clone(), layout.clone())
            };
            if let Err(error) = persist_preferences(&self.paths.settings, &self.settings) {
                if let Some(previous) = previous {
                    self.settings.call_layouts.insert(room.id.clone(), previous);
                } else {
                    self.settings.call_layouts.remove(&room.id);
                }
                eprintln!("call layout settings: {error:#}");
                return Err(Error::Persist);
            }
        }
        room.call_layout = layout.clone();
        Ok(Event::Room { session, layout })
    }

    fn set_call_streams_only(&mut self, enabled: bool) -> Result<Event, Error> {
        if enabled != self.settings.only_streams {
            let previous = std::mem::replace(&mut self.settings.only_streams, enabled);
            if let Err(error) = persist_preferences(&self.paths.settings, &self.settings) {
                self.settings.only_streams = previous;
                eprintln!("call stage settings: {error:#}");
                return Err(Error::Persist);
            }
        }
        Ok(Event::StreamsOnly(enabled))
    }
}
