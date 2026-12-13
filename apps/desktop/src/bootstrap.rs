use anyhow::Context;
use campfire_application::build_information::BuildInformation;
use campfire_infrastructure::{reports, storage};
use campfire_platform::{DesktopOverlay, DesktopTray, InstanceGuard, NativeActivation};
use campfire_presentation::localization::{self, main_window_copy, profile_copy, tr};
use campfire_session::{profile_import::ImportOutcome, profile_settings};
use std::{
    path::Path,
    sync::{Arc, LazyLock},
};

const BUILD_MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/build-manifest.json"));
static BUILD_INFORMATION: LazyLock<BuildInformation> =
    LazyLock::new(|| reports::build_information(BUILD_MANIFEST));

#[derive(Clone, Copy, Debug)]
enum StartupFailure {
    #[cfg(feature = "ui-fixture")]
    FixtureLocation,
    #[cfg(feature = "ui-fixture")]
    FixtureProfile,
    DataDirectory,
    ProfileLocked,
    ProfileOpen,
    ProfileWindow,
    MainWindow,
    UpdateInstall,
    UpdateRequiresClosedApp,
}

impl std::fmt::Display for StartupFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

fn startup_message(error: &anyhow::Error) -> &'static str {
    use campfire_updater::InstallerFailure;

    if error.is::<profile_settings::NewerProfile>() {
        return tr!(iced_startup_profile_newer_version);
    }
    if let Some(failure) = error.downcast_ref::<InstallerFailure>() {
        return match failure {
            InstallerFailure::SettingsRequired => tr!(iced_startup_update_settings_required),
            InstallerFailure::RequiresClosedApp => tr!(iced_startup_update_close_app),
            InstallerFailure::Relaunch => tr!(iced_startup_update_relaunch_failed),
        };
    }
    match error.downcast_ref::<StartupFailure>() {
        #[cfg(feature = "ui-fixture")]
        Some(StartupFailure::FixtureLocation) => tr!(iced_startup_fixture_location),
        #[cfg(feature = "ui-fixture")]
        Some(StartupFailure::FixtureProfile) => tr!(iced_startup_fixture_profile),
        Some(StartupFailure::DataDirectory) => tr!(iced_startup_data_directory),
        Some(StartupFailure::ProfileLocked) => tr!(iced_startup_profile_locked),
        Some(StartupFailure::ProfileOpen) => tr!(iced_startup_profile_open_failed),
        Some(StartupFailure::ProfileWindow) => tr!(iced_startup_profile_window),
        Some(StartupFailure::MainWindow) => tr!(iced_startup_main_window),
        Some(StartupFailure::UpdateInstall) => tr!(iced_startup_update_failed),
        Some(StartupFailure::UpdateRequiresClosedApp) => tr!(iced_startup_update_close_app),
        None => tr!(iced_startup_error),
    }
}

fn select_saved_language(directory: &Path) {
    if let Some(language) = profile_settings::startup_language(directory) {
        localization::select(language.code());
    }
}

pub(crate) fn run() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == "--build-info")
    {
        println!("{}", BUILD_MANIFEST);
        return;
    }
    if campfire_media::is_worker() {
        std::process::exit(if campfire_media::serve().is_ok() {
            0
        } else {
            1
        });
    }
    if let Err(error) = launch() {
        eprintln!("Campfire: {error:#}");
        let command = std::env::args_os().nth(1);
        if command
            .as_deref()
            .is_some_and(|argument| argument == "--apply-portable-update")
            && let Some(directory) = campfire_updater::installer_settings_directory()
        {
            select_saved_language(&directory);
        }
        if !matches!(
            command.as_deref().and_then(|argument| argument.to_str()),
            Some("--create-update-key" | "--sign-portable-update")
        ) {
            campfire_platform::desktop_ui::show_startup_error(
                tr!(iced_startup_error_title),
                startup_message(&error),
            );
        }
        std::process::exit(1);
    }
}

fn launch() -> anyhow::Result<()> {
    #[cfg(feature = "ui-fixture")]
    {
        storage::validate_ui_fixture_directory().context(StartupFailure::FixtureLocation)?;
        anyhow::ensure!(
            std::env::var_os("CAMPFIRE_TEST_PROFILE").is_some(),
            StartupFailure::FixtureProfile
        );
    }
    if !cfg!(feature = "ui-fixture") {
        match campfire_updater::run_command(std::env::args_os().skip(1), lock_installation) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) if error.is::<StartupFailure>() => return Err(error),
            Err(error) => return Err(error.context(StartupFailure::UpdateInstall)),
        }
    }
    let _session_instance = if cfg!(feature = "ui-fixture") {
        None
    } else {
        let Some(instance) = InstanceGuard::acquire()? else {
            return Ok(());
        };
        Some(instance)
    };
    #[cfg(feature = "ui-fixture")]
    let paths = storage::initialize_fixture().context(StartupFailure::DataDirectory)?;
    #[cfg(not(feature = "ui-fixture"))]
    let paths = storage::initialize().context(StartupFailure::DataDirectory)?;
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
    {
        Some("--iced-profile") => run_iced_profile(paths),
        _ => {
            if run_iced_main(paths)? {
                drop(_session_instance);
                // Relaunch only this binary, after both the profile lock and
                // the OS instance guard are gone. No ticket in the arguments.
                std::process::Command::new(std::env::current_exe()?)
                    .spawn()
                    .context(StartupFailure::MainWindow)?;
            }
            Ok(())
        }
    }
}

fn lock_installation(directory: &Path) -> anyhow::Result<(std::fs::File, InstanceGuard)> {
    let session =
        InstanceGuard::acquire_for_update()?.context(StartupFailure::UpdateRequiresClosedApp)?;
    let paths = storage::DataPaths::in_directory(directory)?;
    Ok((paths.lock_instance()?, session))
}

fn load_profile(
    directory: &Path,
) -> anyhow::Result<storage::LoadedJson<profile_settings::Settings>> {
    use campfire_application::profile::StartupNotice;

    let (mut loaded, restore) = profile_settings::open_on_startup(directory).map_err(|error| {
        select_saved_language(directory);
        error.context(StartupFailure::ProfileOpen)
    })?;
    localization::select(&loaded.value.interface_language);
    match restore {
        ImportOutcome::Restored => loaded.notice = Some(StartupNotice::ProfileRestored),
        ImportOutcome::KeptCurrent(detail) => {
            eprintln!("profile restoration cancelled: {detail}");
            loaded.notice = Some(StartupNotice::RestoreCancelled);
        }
        ImportOutcome::Idle => {}
    }
    Ok(loaded)
}

fn lock_profile(paths: &storage::DataPaths) -> anyhow::Result<std::fs::File> {
    paths.lock_instance().map_err(|error| {
        select_saved_language(&paths.settings);
        error.context(StartupFailure::ProfileLocked)
    })
}

fn run_iced_profile(paths: storage::DataPaths) -> anyhow::Result<()> {
    let _instance_lock = lock_profile(&paths)?;
    let loaded = load_profile(&paths.settings)?;
    campfire_presentation::run_profile_editor(
        loaded.value.identity_preferences(),
        profile_settings::JsonProfileStore(paths.settings),
        profile_copy(),
        loaded.value.appearance,
        loaded.notice,
        iced_activation(None),
    )
    .context(StartupFailure::ProfileWindow)
}

fn run_iced_main(paths: storage::DataPaths) -> anyhow::Result<bool> {
    use campfire_presentation::{MainWindowSetup, SavedRoom, SettingsSetup};
    use campfire_session::room_workspace::{self, DesktopRoomWorkspace};

    let _profile_lock = lock_profile(&paths)?;
    let mut loaded = load_profile(&paths.settings)?;
    campfire_updater::remove_installer(&paths.root);
    loaded
        .value
        .fill_missing_steam_profile(tr!(friend), |include_avatar| {
            // The fixture keeps the default name fallback without reading the operator's Steam profile.
            if cfg!(feature = "ui-fixture") {
                None
            } else {
                campfire_infrastructure::steam::local_profile(include_avatar)
            }
        });
    let saved = loaded
        .value
        .rooms
        .iter()
        .map(|room| SavedRoom {
            id: room.id.clone(),
            title: room.name.clone(),
        })
        .collect();
    let history = campfire_networking::history::start(paths.chats.clone());
    let local_avatar = loaded
        .value
        .avatar
        .as_ref()
        .and_then(|avatar| avatar.display_avatar());
    let notifications = Arc::new(
        campfire_infrastructure::notifications::DesktopNotifications::new(!cfg!(
            feature = "ui-fixture"
        )),
    );
    let attachment_files =
        campfire_infrastructure::attachments::LocalAttachments::new(paths.files.clone());
    let desktop_ui = Arc::new(campfire_platform::desktop_ui::DesktopUi);
    let setup = MainWindowSetup {
        #[cfg(feature = "ui-fixture")]
        crowded_room_fixture: std::env::var("CAMPFIRE_TEST_PROFILE")
            .is_ok_and(|profile| profile == "crowded-room"),
        #[cfg(feature = "ui-fixture")]
        stream_menu_fixture: std::env::var("CAMPFIRE_TEST_PROFILE")
            .is_ok_and(|profile| profile == "stream-menu"),
        attachment_images: Arc::new(attachment_files.clone()),
        chat_media: Box::new(campfire_infrastructure::chat_media::PortableLibrary::new(
            paths.root.join("Media"),
        )),
        chat_web: Arc::new(campfire_platform::chat_web::DesktopChatWeb::new(
            paths.root.clone(),
        )),
        tray: Arc::new(DesktopTray::new(localization::tray_labels())),
        overlay: loaded.value.game_overlay.clone(),
        global_shortcuts: loaded.value.global_shortcuts.clone(),
        show_call_chat: loaded.value.show_call_chat,
        overlay_platform: Arc::new(DesktopOverlay::default()),
        saved,
        unread: room_workspace::read_unread_rooms(&loaded.value),
        library: room_workspace::read_library_preferences(&loaded.value),
        geometry: room_workspace::read_window_geometry(&paths.settings),
        #[cfg(windows)]
        native_placement: Arc::new(campfire_platform::window_geometry::DesktopPlacement),
        notice: loaded.notice,
        local_avatar: local_avatar.clone(),
        participants_visible: loaded.value.show_members,
        call_streams_only: loaded.value.only_streams,
        notification_publisher: notifications.clone(),
        settings: SettingsSetup {
            identity: loaded.value.identity_preferences(),
            status: room_workspace::status_preferences(&loaded.value),
            game_activity: room_workspace::game_activity_preferences(&loaded.value),
            desktop_ui: desktop_ui.clone(),
            interface: room_workspace::interface_preferences(&loaded.value),
            voice: room_workspace::read_voice_preferences(&loaded.value),
            network: room_workspace::read_network_preferences(&loaded.value),
            notifications: room_workspace::read_notification_preferences(&loaded.value),
            storage: Box::new(campfire_infrastructure::storage_usage::Workspace::start(
                paths.root.clone(),
            )?),
            profile_copy: profile_copy(),
            build_information: || &BUILD_INFORMATION,
            license_catalog: reports::license_catalog,
        },
        copy_for_language: main_window_copy,
        screen_share: room_workspace::screen_share::preferences(&loaded.value),
        history_search: Box::new(
            campfire_infrastructure::history::rooms::FilesystemHistorySearch::new(history.clone()),
        ),
    };
    let report_exporter = reports::ReportExport::bundled(paths.settings.clone(), BUILD_MANIFEST);
    let retention =
        campfire_infrastructure::history::rooms::JsonRetentionSettings(paths.settings.clone());

    let media = Arc::new(campfire_platform::room_media::DesktopMedia::default());
    let live_frames = Arc::new(media.frames.clone());
    #[cfg(feature = "ui-fixture")]
    let _fixture_video = if setup.stream_menu_fixture {
        Some(media.frames.start_ui_fixture(&format!("{:064x}", 2))?)
    } else {
        None
    };
    #[cfg(windows)]
    let update_channel = campfire_application::updates::Channel::Windows;
    #[cfg(target_os = "linux")]
    let update_channel = if campfire_platform::package_launcher().is_some() {
        campfire_application::updates::Channel::SystemPackage
    } else {
        campfire_application::updates::Channel::Portable
    };
    let updater = (!cfg!(feature = "ui-fixture")).then(|| {
        Arc::new(campfire_updater::PortableUpdater::new(
            paths.root.clone(),
            update_channel,
        )) as Arc<dyn campfire_application::updates::Backend>
    });
    let workspace = DesktopRoomWorkspace::new(room_workspace::Setup {
        application_version: env!("CARGO_PKG_VERSION"),
        paths,
        settings: loaded.value,
        history,
        attachment_files,
        retention_settings: Box::new(retention),
        updater,
        local_avatar,
        identity_store: Arc::new(campfire_infrastructure::profile_keys::PortableIdentityStore),
        platform: room_workspace::Platform {
            media,
            ui: desktop_ui,
            copy: Arc::new(localization::DesktopCopy),
        },
    })?;
    let restart = workspace.session_restart();
    campfire_presentation::run_main_window(
        workspace,
        report_exporter,
        setup,
        live_frames,
        iced_activation(Some(notifications)),
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/Campfire.rgba"
        )),
    )
    .context(StartupFailure::MainWindow)?;
    Ok(restart.load(std::sync::atomic::Ordering::Acquire))
}

fn iced_activation(
    notifications: Option<Arc<campfire_infrastructure::notifications::DesktopNotifications>>,
) -> campfire_presentation::WindowActivation {
    let native = NativeActivation::default();
    #[cfg(windows)]
    {
        campfire_presentation::WindowActivation::new(native.clone()).with_attach(move |window| {
            if let Err(error) = native.attach(window) {
                eprintln!("Активация окна: {error:#}");
            }
            if let Some(notifications) = &notifications
                && let Err(error) = notifications.attach(window)
            {
                eprintln!("Уведомления: {error:#}");
            }
        })
    }
    #[cfg(target_os = "linux")]
    {
        let _ = notifications;
        campfire_presentation::WindowActivation::new(native)
    }
}
