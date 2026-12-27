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

pub fn installs_wait_for_unsaved_history(root: &Path, platform: Platform) -> anyhow::Result<()> {
    use campfire_application::{
        history::RoomHistory,
        updates::{Backend, Channel, Failure, InstallerWaiting, Offer, Request, Status},
    };
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    #[derive(Default)]
    struct FixtureInstaller {
        launches: AtomicUsize,
        expired: Arc<std::sync::atomic::AtomicBool>,
    }
    impl Backend for FixtureInstaller {
        fn channel(&self) -> Channel {
            Channel::Windows
        }
        fn publisher_pinned(&self) -> bool {
            true
        }
        fn pin(&self, _: &Path) -> Result<(), Failure> {
            unreachable!()
        }
        fn check(&self, _: bool) -> Result<Option<Offer>, Failure> {
            Ok(Some(Offer {
                sequence: 1,
                manifest: Vec::new(),
            }))
        }
        fn download(&self, _: &Offer) -> Result<PathBuf, Failure> {
            Ok("synthetic".into())
        }
        fn launch(&self, path: &Path) -> Result<InstallerWaiting, Failure> {
            assert_eq!(path, Path::new("synthetic"));
            self.launches.fetch_add(1, Ordering::SeqCst);
            let expired = self.expired.clone();
            Ok(Box::new(move || Ok(!expired.load(Ordering::SeqCst))))
        }
    }

    for automatic in [false, true]
        .into_iter()
        .filter(|automatic| !automatic || cfg!(windows))
    {
        let fixture = root.join(campfire_infrastructure::random_id());
        let paths = DataPaths::in_directory(&fixture)?;
        let room = "d".repeat(64);
        let blocked = paths.chats.join(format!("{room}.jsonl"));
        std::fs::create_dir_all(&blocked)?;
        let history = campfire_networking::history::start(paths.chats.clone());
        let message = serde_json::from_value(serde_json::json!({
            "id": "pending", "author": "author", "name": "Name", "timestamp": 1, "text": "pending"
        }))?;
        assert!(history.queue_message(&room, &message, 1).is_none());
        let installer = Arc::new(FixtureInstaller::default());
        let mut workspace = DesktopRoomWorkspace::start_worker(
            Setup {
                application_version: "test",
                attachment_files: LocalAttachments::new(paths.files.clone()),
                retention_settings: Box::new(JsonRetentionSettings(paths.settings.clone())),
                history: history.clone(),
                paths,
                settings: Settings {
                    #[cfg(windows)]
                    check_github_updates_at_startup: automatic,
                    ..Settings::default()
                },
                updater: Some(installer.clone()),
                local_avatar: None,
                identity_store: Arc::new(PortableIdentityStore),
                platform: platform.clone(),
            },
            campfire_networking::mode::EndpointMode::Loopback,
        )?;
        if !automatic {
            workspace.request_update(Request::CheckAndInstall)?;
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut waiting = false;
        let mut expired_once = false;
        loop {
            let event = workspace
                .worker
                .wait_for_room_event(deadline.saturating_duration_since(Instant::now()))?;
            if let RoomEvent::Updates(state) = event {
                match state.status {
                    Status::WaitingForIdle if !waiting => {
                        std::thread::sleep(Duration::from_millis(150));
                        assert_eq!(installer.launches.load(Ordering::SeqCst), 0);
                        std::fs::remove_dir(&blocked)?;
                        assert!(history.flush_pending_messages());
                        waiting = true;
                    }
                    Status::InstallerStarted if !expired_once => {
                        assert!(state.busy);
                        installer.expired.store(true, Ordering::SeqCst);
                    }
                    Status::InstallFailed => {
                        assert!(!state.busy);
                        assert_eq!(installer.launches.load(Ordering::SeqCst), 1);
                        expired_once = true;
                        installer.expired.store(false, Ordering::SeqCst);
                        workspace.request_update(Request::CheckAndInstall)?;
                    }
                    Status::InstallerStarted => break,
                    _ => {}
                }
            }
        }
        drop(workspace);
        assert!(waiting && expired_once);
        assert_eq!(installer.launches.load(Ordering::SeqCst), 2);
        assert_eq!(history.load(&room)?.len(), 1);
        std::fs::remove_dir_all(fixture)?;
    }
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
