use super::{DesktopRoomWorkspace, Platform, Settings, Setup};
use campfire_application::{
    network_settings::{
        self, LocalEndpoint, Workspace,
        binding::{BindingReason, ProfileBindingFailure, ServiceKind},
    },
    room::{
        RoomError, RoomEvent, RoomRequest, RoomWorkspace, admission::AdmissionFailure,
        notice::ConnectionCause,
    },
};
use campfire_infrastructure::{
    attachments::LocalAttachments, history::rooms::JsonRetentionSettings,
    profile_keys::PortableIdentityStore, storage::DataPaths,
};
use std::path::Path;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub fn room_entry_receives_the_invitation_error_and_the_final_shared_socket_failure(
    root: &Path,
    platform: Platform,
) -> anyhow::Result<()> {
    let fixture = root.join(crate::identifiers::random_id());
    let paths = DataPaths::in_directory(&fixture)?;
    let port_file = paths.settings.join("room-ports.json");
    std::fs::write(&port_file, b"broken")?;
    let history = campfire_networking::history::start(paths.chats.clone());
    let attachments = LocalAttachments::new(paths.files.clone());
    let retention = Box::new(JsonRetentionSettings(paths.settings.clone()));
    let mut workspace = DesktopRoomWorkspace::new(Setup {
        paths,
        settings: Settings::default(),
        history,
        attachment_files: attachments,
        retention_settings: retention,
        updater: None,
        local_avatar: None,
        identity_store: Arc::new(PortableIdentityStore),
        platform,
    })?;
    let failure = ProfileBindingFailure {
        service: ServiceKind::Room,
        reason: BindingReason::SavedPortsUnreadable,
    };
    for (request, expected) in [
        (
            RoomRequest::Join("not an invitation".into()),
            RoomEvent::OpenFailed(RoomError::InvalidInvitation(
                AdmissionFailure::InvitationPrefix,
            )),
        ),
        (
            RoomRequest::Create("Fixture".into()),
            RoomEvent::Closed(RoomError::ConnectionFailed(ConnectionCause::Binding(
                failure.clone(),
            ))),
        ),
    ] {
        workspace.open(request)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let event = workspace
                .worker
                .wait_for_room_event(deadline.saturating_duration_since(Instant::now()))?;
            if matches!(
                event,
                RoomEvent::Closed(_) | RoomEvent::OpenFailed(_) | RoomEvent::Opened { .. }
            ) {
                assert_eq!(event, expected);
                break;
            }
        }
    }
    workspace.request_network_settings(network_settings::Request::Refresh)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let event = workspace
            .worker
            .wait_for_room_event(deadline.saturating_duration_since(Instant::now()))?;
        if let RoomEvent::NetworkSettings(network_settings::Event::Refreshed { route, .. }) = event
        {
            assert_eq!(route.local, LocalEndpoint::Failed(failure));
            break;
        }
    }
    assert_eq!(std::fs::read(port_file)?, b"broken");
    drop(workspace);
    std::fs::remove_dir_all(fixture)?;
    Ok(())
}

pub fn wake_is_retained_and_coalesced_until_the_window_drains_events() {
    crate::test_support::wake_is_retained_and_coalesced_until_the_window_drains_events();
}
