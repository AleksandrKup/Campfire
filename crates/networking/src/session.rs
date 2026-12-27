//! Connect the desktop application ports to the contact and room runtimes.

use super::{contacts, room};
use campfire_application::{
    chat::attachment_offer::{AttachmentOffer, AttachmentOutbox},
    session::{CommandSink, EventSource, QueueUnavailable, SessionId},
};
use std::{
    collections::{BTreeSet, VecDeque},
    path::PathBuf,
    sync::Arc,
};
use tokio::sync::mpsc::{Sender, error::TrySendError};

pub struct Queue<'a, Command>(pub &'a Sender<Command>);

fn unavailable<Command>(error: TrySendError<Command>) -> QueueUnavailable {
    match error {
        TrySendError::Full(_) => QueueUnavailable::Full,
        TrySendError::Closed(_) => QueueUnavailable::Closed,
    }
}

impl<Command> CommandSink<Command> for Queue<'_, Command> {
    fn try_send(&self, command: Command) -> Result<(), QueueUnavailable> {
        self.0.try_send(command).map_err(unavailable)
    }

    fn try_send_with(&self, build: &mut dyn FnMut() -> Command) -> Result<(), QueueUnavailable> {
        let slot = self.0.try_reserve().map_err(unavailable)?;
        slot.send(build());
        Ok(())
    }
}

pub struct ContactsConnection(contacts::Service);

impl ContactsConnection {
    pub(crate) fn shared(&self) -> Option<&crate::shared_endpoint::SharedEndpoint> {
        self.0.shared_endpoint.as_ref()
    }

    pub fn resume_pending(
        &self,
        monitor: &campfire_infrastructure::network_resume::Monitor,
        room: Option<&RoomConnection>,
    ) {
        crate::network_resume::forward_pending(
            monitor,
            self.commands(),
            room.map(RoomConnection::commands),
        );
    }

    pub fn network_route(&self) -> campfire_application::network_settings::Route {
        use campfire_application::network_settings::{ActiveAdapter, Mapping, Route};
        use room::PortMappingStatus;
        let (local, mapping) = self
            .0
            .shared_endpoint
            .as_ref()
            .map(|endpoint| endpoint.network_status())
            .unwrap_or_default();
        let adapter = match super::vpn_bypass::active() {
            Ok(None) => ActiveAdapter::Disabled,
            Ok(Some(adapter)) => ActiveAdapter::Bound(adapter.name.clone()),
            Err(error) => ActiveAdapter::Failed(error.clone()),
        };
        let mapping = mapping.map(|status| match status {
            PortMappingStatus::Pending => Mapping::Waiting,
            PortMappingStatus::Active { external, .. } => Mapping::Active(external),
            PortMappingStatus::Unavailable(reason) => Mapping::Unavailable(reason),
        });
        Route {
            local,
            mapping,
            adapter,
        }
    }

    pub fn start(
        directory: PathBuf,
        profile: crate::contact_model::Profile,
        friends: Vec<crate::contact_model::Friend>,
        mode: impl Into<crate::mode::EndpointMode>,
        history: Arc<dyn campfire_application::chat::direct_messages::History>,
        identity_store: Arc<dyn campfire_application::session::IdentityStore>,
    ) -> Self {
        Self(contacts::start_shared(
            directory,
            profile,
            friends,
            mode,
            history,
            identity_store,
        ))
    }

    pub fn commands(&self) -> &dyn CommandSink<contacts::Command> {
        self
    }

    pub fn stop_and_wait(&self) -> anyhow::Result<()> {
        self.0.stop_and_wait()
    }

    pub fn open_room(
        &self,
        settings: PathBuf,
        name: String,
        invite: Option<room::Invite>,
        mode: impl Into<crate::mode::EndpointMode>,
        members: Option<BTreeSet<iroh::PublicKey>>,
        storage: room::RoomStorage,
    ) -> RoomConnection {
        let endpoint = self
            .0
            .shared_endpoint
            .clone()
            .expect("Desktop contacts own the shared UDP endpoint");
        room::start_shared(settings, name, invite, mode, members, endpoint, storage).into()
    }
}

impl CommandSink<contacts::Command> for ContactsConnection {
    fn try_send(&self, command: contacts::Command) -> Result<(), QueueUnavailable> {
        Queue(&self.0.commands).try_send(command)
    }

    fn try_send_with(
        &self,
        build: &mut dyn FnMut() -> contacts::Command,
    ) -> Result<(), QueueUnavailable> {
        Queue(&self.0.commands).try_send_with(build)
    }
}

impl EventSource<contacts::Event> for ContactsConnection {
    fn try_event(&self) -> Option<contacts::Event> {
        self.0.events.try_recv().ok()
    }
}

pub use crate::files::uploads::UploadPause;

/// One place in the old room's bounded queue. It cannot be reused for a
/// different command or published on a subsequently opened connection.
pub struct ClosingRevision(tokio::sync::mpsc::OwnedPermit<room::Command>);

impl ClosingRevision {
    pub fn publish(self, change: crate::chat::revisions::MessageChange) {
        self.0.send(room::Command::ChangeMessage(change));
    }
}

pub struct RoomConnection {
    runtime: room::RoomHandle,
    identity: SessionId,
    pending_admissions: VecDeque<String>,
}

impl From<room::RoomHandle> for RoomConnection {
    fn from(runtime: room::RoomHandle) -> Self {
        Self {
            runtime,
            identity: SessionId::unique(),
            pending_admissions: VecDeque::new(),
        }
    }
}

impl RoomConnection {
    // The change queue and the archive can fill independently. Only the
    // reader for chat traffic should wait while the writer catches up.
    pub fn set_edits_full(&self, full: bool) {
        use std::sync::atomic::Ordering;
        if self.runtime.edits_full.load(Ordering::Relaxed) != full {
            self.runtime.edits_full.store(full, Ordering::Release);
        }
    }

    pub fn reserve_closing_revision(&self) -> Result<ClosingRevision, QueueUnavailable> {
        self.runtime
            .commands
            .clone()
            .try_reserve_owned()
            .map(ClosingRevision)
            .map_err(unavailable)
    }

    /// Keep processing accepted edits after the media session has closed.
    pub fn take_remaining_events(&mut self) -> std::sync::mpsc::Receiver<room::Event> {
        self.runtime.take_remaining_events()
    }

    pub fn chat_backlog(&self) -> room::ChatBacklog {
        self.runtime.chat_backlog.clone()
    }

    pub fn try_room_event(
        &self,
        on_chat: impl FnOnce(),
    ) -> Result<room::Event, std::sync::mpsc::TryRecvError> {
        let event = self.runtime.events.try_recv()?;
        if event.is_chat_record() {
            // Publish busy before acknowledging the last record. Exit must
            // never observe a gap between the inbox and an asynchronous edit.
            on_chat();
            self.runtime.chat_backlog.delivered(&event);
        }
        Ok(event)
    }

    pub fn commands(&self) -> &dyn CommandSink<room::Command> {
        self
    }

    pub fn identity(&self) -> SessionId {
        self.identity
    }

    pub fn queue_automatic_admission(&mut self, id: String) {
        // The room actor bounds concurrent authenticated admission requests.
        self.pending_admissions.push_back(id);
    }

    pub fn finish_admission(&mut self, id: &str) {
        self.pending_admissions.retain(|pending| pending != id);
    }

    /// Return whether the command queue is full and needs another poll.
    pub fn retry_automatic_admissions(&mut self) -> bool {
        send_pending_admissions(&mut self.pending_admissions, &Queue(&self.runtime.commands))
    }

    pub fn publish_contact(&self, address: iroh::EndpointAddr) {
        self.runtime.publish_contact(address);
    }

    pub fn remaining_history(
        &self,
    ) -> impl FnOnce(&str) -> Option<anyhow::Result<crate::history::Startup>> + Send + 'static + use<>
    {
        self.runtime.remaining_history()
    }

    pub fn take_initial_history(
        &self,
        room_id: &str,
    ) -> Option<anyhow::Result<crate::history::Startup>> {
        self.runtime.take_initial_history(room_id)
    }

    pub fn take_history_location(
        &self,
        key: &crate::chat::MessageKey,
    ) -> Option<(Option<u64>, u64)> {
        self.runtime.take_history_location(key)
    }

    pub fn voice_sender(&self) -> &room::VoiceSender {
        &self.runtime.audio
    }

    pub fn voice_events(&self) -> &room::VoiceEvents {
        &self.runtime.audio_events
    }

    pub fn system_audio_rejected(&self) -> u64 {
        self.runtime
            .system_audio_rejected
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn sharing_output(
        &self,
    ) -> (
        &Sender<crate::video_wire::CapturedVideo>,
        &Sender<campfire_audio::desktop_capture::CapturedAudio>,
        &Arc<crate::video_wire::VideoSendPressure>,
    ) {
        (
            &self.runtime.screen,
            &self.runtime.system_audio,
            &self.runtime.video_send_pressure,
        )
    }

    pub fn screen_delivery(&self) -> &room::ScreenDelivery {
        &self.runtime.screen_delivery
    }

    /// Reserve a restart only after all peer uploads finish. New uploads resume on drop.
    pub fn pause_uploads_if_idle(&self) -> Option<UploadPause> {
        self.runtime.uploads.pause_when_idle()
    }

    pub fn revoke_uploads(&self, message: &str) {
        self.runtime.revoke_uploads(message);
    }

    pub fn uploads(&self) -> Vec<crate::files::progress::OutgoingTransfer> {
        self.runtime.uploads.snapshot()
    }

    pub fn cancel_upload(&self, attachment: &str, recipient: &str) {
        self.runtime.uploads.cancel(attachment, recipient);
    }
}

fn send_pending_admissions(
    pending: &mut VecDeque<String>,
    commands: &dyn CommandSink<room::Command>,
) -> bool {
    while let Some(id) = pending.front() {
        match commands.try_send_with(&mut || room::Command::AdmissionDecision {
            id: id.clone(),
            allow: true,
        }) {
            Ok(()) => {
                pending.pop_front();
            }
            Err(QueueUnavailable::Full) => return true,
            Err(QueueUnavailable::Closed) => {
                pending.clear();
                break;
            }
        }
    }
    false
}

impl CommandSink<room::Command> for RoomConnection {
    fn try_send(&self, command: room::Command) -> Result<(), QueueUnavailable> {
        Queue(&self.runtime.commands).try_send(command)
    }

    fn try_send_with(
        &self,
        build: &mut dyn FnMut() -> room::Command,
    ) -> Result<(), QueueUnavailable> {
        Queue(&self.runtime.commands).try_send_with(build)
    }
}

impl AttachmentOutbox for RoomConnection {
    fn try_offer(&self, offer: AttachmentOffer) -> Result<(), AttachmentOffer> {
        room::RoomAttachmentOutbox(&self.runtime.commands).try_offer(offer)
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn automatic_admission_waits_for_command_capacity() {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        let commands = Queue(&sender);
        commands
            .try_send(room::Command::CreateInvitation(Default::default()))
            .unwrap();
        let mut pending = VecDeque::from([String::from("request")]);

        assert!(send_pending_admissions(&mut pending, &commands));
        assert_eq!(pending.front().map(String::as_str), Some("request"));
        assert!(matches!(
            receiver.try_recv(),
            Ok(room::Command::CreateInvitation(_))
        ));

        assert!(!send_pending_admissions(&mut pending, &commands));
        assert!(pending.is_empty());
        assert!(matches!(
            receiver.try_recv(),
            Ok(room::Command::AdmissionDecision { id, allow: true }) if id == "request"
        ));

        drop(receiver);
        pending.push_back(String::from("disconnected"));
        assert!(!send_pending_admissions(&mut pending, &commands));
        assert!(pending.is_empty());
    }
}
