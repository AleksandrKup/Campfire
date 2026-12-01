use super::{DesktopRoomWorkspace, Platform, Settings, Setup};
use campfire_application::{
    diagnostics::{Error as DiagnosticsError, Workspace as DiagnosticsWorkspace},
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
    let fixture = root.join(campfire_infrastructure::random_id());
    let paths = DataPaths::in_directory(&fixture)?;
    let port_file = paths.settings.join("room-ports.json");
    std::fs::write(&port_file, b"broken")?;
    let history = campfire_networking::history::start(paths.chats.clone());
    let attachments = LocalAttachments::new(paths.files.clone());
    let retention = Box::new(JsonRetentionSettings(paths.settings.clone()));
    let mut workspace = DesktopRoomWorkspace::new(Setup {
        application_version: env!("CARGO_PKG_VERSION"),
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

pub async fn diagnostics_export_keeps_live_counts_and_omits_profile_details(
    root: &Path,
    platform: Platform,
) -> anyhow::Result<()> {
    let fixture = root.join(campfire_infrastructure::random_id());
    let paths = DataPaths::in_directory(&fixture)?;
    let settings_dir = paths.settings.clone();
    let history = campfire_networking::history::start(paths.chats.clone());
    let attachments = LocalAttachments::new(paths.files.clone());
    let retention = Box::new(JsonRetentionSettings(paths.settings.clone()));
    let mut workspace = DesktopRoomWorkspace::start_worker(
        Setup {
            application_version: "1.2.3-fixture",
            paths,
            settings: Settings {
                name: "private synthetic display name".into(),
                input_device: "private synthetic device name".into(),
                microphone_gain_percent: 138,
                push_to_talk: true,
                voice_activation: campfire_application::voice::settings::VoiceActivation {
                    enabled: true,
                    ..Default::default()
                },
                screen_frames_per_second: 60,
                ..Default::default()
            },
            history,
            attachment_files: attachments,
            retention_settings: retention,
            updater: None,
            local_avatar: None,
            identity_store: Arc::new(PortableIdentityStore),
            platform,
        },
        campfire_networking::mode::EndpointMode::Loopback,
    )?;

    assert_eq!(
        workspace.reveal_diagnostics().await,
        Err(DiagnosticsError::NoReport)
    );
    workspace.open(RoomRequest::Create("private synthetic room name".into()))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let room = loop {
        match workspace
            .worker
            .wait_for_room_event(deadline.saturating_duration_since(Instant::now()))?
        {
            RoomEvent::Opened { room, .. } => break room,
            RoomEvent::Closed(error) | RoomEvent::OpenFailed(error) => return Err(error.into()),
            _ => {}
        }
    };
    let path = workspace.export_diagnostics(7).await?;
    assert_eq!(
        path.parent(),
        Some(settings_dir.join("Diagnostics").as_path())
    );
    let bytes = std::fs::read_to_string(path)?;
    assert!(!bytes.contains(&room.id));
    assert!(!bytes.contains("private synthetic"));
    let report: serde_json::Value = serde_json::from_str(&bytes)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["application"]["version"], "1.2.3-fixture");
    assert_eq!(report["session"]["room_connected"], true);
    assert_eq!(report["session"]["saved_rooms_count"], 1);
    assert_eq!(report["session"]["loaded_messages_count"], 7);
    assert_eq!(report["audio"]["input_gain_percent"], 138);
    assert_eq!(report["audio"]["custom_input_device"], true);
    assert_eq!(report["audio"]["voice_activation_effective"], false);
    assert_eq!(report["screen"]["configured_frames_per_second"], 60);

    drop(workspace);
    std::fs::remove_dir_all(&fixture)?;
    Ok(())
}
