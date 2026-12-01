//! Route retention commands and events between the workspace and its owner.

use super::{Controller as RoomController, DesktopRoomWorkspace, Intent};
use campfire_application::{
    history::retention::{ActiveRoom, Event, Output, Request, Workspace},
    room::RoomEvent,
    session::QueueUnavailable,
};
use std::time::Instant;

impl Workspace for DesktopRoomWorkspace {
    fn submit_retention(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        self.queue(Intent::Retention(request))
    }
}

pub(super) fn emit(output: &super::Output<RoomEvent>) -> impl FnMut(Output) + '_ {
    move |event| match event {
        Output::Event(event) => output.send(RoomEvent::HistoryRetention(event)),
        Output::Diagnostic { operation, cause } => eprintln!("{operation}: {cause:#}"),
    }
}

impl RoomController {
    pub(super) fn publish_retention(&self) {
        self.output.send(RoomEvent::HistoryRetention(Event::Status(
            self.retention.status(),
        )));
    }

    pub(super) fn apply_retention(&mut self, request: Request) {
        self.retention
            .submit(request, Instant::now(), emit(&self.output));
    }

    pub(super) fn prepare_retention_room_transition(&mut self) {
        self.retention
            .before_open(Instant::now(), emit(&self.output));
    }

    pub(super) fn stop_retention(&mut self) {
        self.retention.stop(emit(&self.output));
    }

    pub(super) fn poll_retention(&mut self) {
        let active = match &self.room {
            None => ActiveRoom::Closed,
            Some(session) => session
                .room
                .as_ref()
                .map_or(ActiveRoom::Opening, |room| ActiveRoom::Open(&room.id)),
        };
        self.retention.poll(
            self.history.as_ref(),
            active,
            Instant::now,
            emit(&self.output),
        );
    }
}

#[cfg(feature = "test-support")]
pub(super) mod tests;
