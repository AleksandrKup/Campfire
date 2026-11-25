//! Connect the desktop application ports to the contact and room runtimes.

use super::{contacts, room};
use campfire_application::{
    chat::attachment_offer::{AttachmentOffer, AttachmentOutbox},
    session::{CommandSink, EventSource, QueueUnavailable, SessionId},
};
use std::{
    collections::BTreeSet,
    net::SocketAddrV4,
    path::PathBuf,
    sync::{Arc, Weak},
};
use tokio::sync::mpsc::{Sender, error::TrySendError};

pub(crate) struct Queue<'a, Command>(pub(crate) &'a Sender<Command>);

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

pub(crate) struct ContactsConnection(contacts::Service);

pub(crate) fn start_contacts(
    directory: &std::path::Path,
    settings: &crate::profile_settings::Settings,
) -> ContactsConnection {
    if settings.bypass_vpn {
        super::vpn_bypass::configure(settings.vpn_adapter.as_ref());
    }
    ContactsConnection::start(
        directory.to_path_buf(),
        settings.contact_profile(),
        settings.friends.clone(),
        settings.network_mode,
    )
}

impl ContactsConnection {
    fn start(
        settings: PathBuf,
        profile: crate::contacts::Profile,
        friends: Vec<crate::contacts::Friend>,
        mode: super::mode::NetworkMode,
    ) -> Self {
        let history = Arc::new(campfire_infrastructure::history::JsonHistory::new(
            settings.join("DirectMessages"),
        ));
        Self(contacts::start_shared(
            settings, profile, friends, mode, history,
        ))
    }

    pub(crate) fn commands(&self) -> &dyn CommandSink<contacts::Command> {
        self
    }

    pub(crate) fn network_status(
        &self,
    ) -> Option<(Option<SocketAddrV4>, Option<room::PortMappingStatus>)> {
        self.0
            .shared_endpoint
            .as_ref()
            .map(|endpoint| endpoint.network_status())
    }

    pub(crate) fn stop_and_wait(&self) -> anyhow::Result<()> {
        self.0.stop_and_wait()
    }

    pub(crate) fn open_room(
        &self,
        settings: PathBuf,
        name: String,
        invite: Option<room::Invite>,
        mode: super::mode::NetworkMode,
        members: Option<BTreeSet<iroh::PublicKey>>,
        history: crate::history::HistoryService,
    ) -> RoomConnection {
        let endpoint = self
            .0
            .shared_endpoint
            .clone()
            .expect("Desktop contacts own the shared UDP endpoint");
        room::start_shared(settings, name, invite, mode, members, endpoint, history).into()
    }

    #[cfg(test)]
    pub(crate) fn fixture_endpoint(&self) -> super::shared_endpoint::SharedEndpoint {
        self.0.shared_endpoint.clone().unwrap()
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

pub(crate) struct RoomConnection {
    runtime: room::RoomHandle,
    identity: SessionId,
}

impl From<room::RoomHandle> for RoomConnection {
    fn from(runtime: room::RoomHandle) -> Self {
        Self {
            runtime,
            identity: SessionId::unique(),
        }
    }
}

impl RoomConnection {
    pub(super) fn try_room_event(&self) -> Result<room::Event, std::sync::mpsc::TryRecvError> {
        self.runtime.events.try_recv()
    }

    pub(crate) fn commands(&self) -> &dyn CommandSink<room::Command> {
        self
    }

    pub(crate) fn identity(&self) -> SessionId {
        self.identity
    }

    pub(crate) fn publish_contact(&self, address: iroh::EndpointAddr) {
        self.runtime.publish_contact(address);
    }

    pub(crate) fn take_initial_history(
        &self,
        room_id: &str,
    ) -> Option<anyhow::Result<crate::history::timeline::Startup>> {
        self.runtime.take_initial_history(room_id)
    }

    pub(crate) fn take_history_location(
        &self,
        key: &crate::chat::MessageKey,
    ) -> Option<(Option<u64>, u64)> {
        self.runtime.take_history_location(key)
    }

    pub(crate) fn voice_sender(&self) -> &room::VoiceSender {
        &self.runtime.audio
    }

    pub(crate) fn voice_events(&self) -> &room::VoiceEvents {
        &self.runtime.audio_events
    }

    pub(crate) fn stream_pressure(
        &self,
    ) -> campfire_application::media_statistics::SendPressureSample {
        self.runtime.video_send_pressure.sample()
    }

    pub(crate) fn register_video(&self, peer: &str, input: Weak<crate::media::video::PlayerInput>) {
        self.runtime.screen_delivery.watch(peer, input);
    }

    pub(crate) fn register_screen_audio(
        &self,
        peer: &str,
        input: Weak<crate::media::audio::ScreenAudioInput>,
    ) {
        self.runtime.screen_delivery.watch_audio(peer, input);
    }

    pub(crate) fn unregister_stream(&self, peer: &str) {
        self.runtime.screen_delivery.unwatch(peer);
    }

    pub(crate) fn attachment_uploads(&self, id: &str) -> Vec<super::files::uploads::Upload> {
        self.runtime.uploads.for_attachment(id)
    }

    pub(crate) fn revoke_uploads(&self, message: &str) {
        self.runtime.uploads.revoke_message(message);
    }

    #[cfg(test)]
    pub(crate) fn stop_and_wait(&self) -> anyhow::Result<()> {
        self.runtime.stop_and_wait()
    }

    #[cfg(test)]
    pub(crate) fn fixture_runtime(&self) -> &room::RoomHandle {
        &self.runtime
    }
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

impl EventSource<room::Event> for RoomConnection {
    fn try_event(&self) -> Option<room::Event> {
        self.try_room_event().ok()
    }
}

impl AttachmentOutbox for RoomConnection {
    fn try_offer(&self, offer: AttachmentOffer) -> Result<(), AttachmentOffer> {
        room::RoomAttachmentOutbox(&self.runtime.commands).try_offer(offer)
    }
}

impl campfire_application::screen_share::ShareTarget<crate::media::share_session::ShareRequest<'_>>
    for RoomConnection
{
    type Preparation = crate::media::share_session::PreparedShare;

    fn prepare_share(
        &self,
        request: crate::media::share_session::ShareRequest<'_>,
    ) -> Self::Preparation {
        Self::Preparation::start(
            request,
            self.runtime.screen.clone(),
            &self.runtime.system_audio,
            self.runtime.video_send_pressure.clone(),
        )
    }
}
