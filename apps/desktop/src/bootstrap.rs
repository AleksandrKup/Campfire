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
        if !matches!(
            command.as_deref().and_then(|argument| argument.to_str()),
            Some("--create-update-key" | "--sign-portable-update")
        ) {
            campfire_platform::desktop_ui::show_startup_error(
                tr!(iced_startup_error_title),
                &format!("{error:#}"),
            );
        }
        std::process::exit(1);
    }
}

fn launch() -> anyhow::Result<()> {
    #[cfg(feature = "ui-fixture")]
    {
        storage::validate_ui_fixture_directory()?;
        anyhow::ensure!(
            std::env::var_os("CAMPFIRE_TEST_PROFILE").is_some(),
            "Тестовому окну нужен отдельный профиль CAMPFIRE_TEST_PROFILE"
        );
    }
    if !cfg!(feature = "ui-fixture")
        && campfire_updater::run_command(std::env::args_os().skip(1), lock_installation)?
    {
        return Ok(());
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
    let paths = storage::initialize_fixture()?;
    #[cfg(not(feature = "ui-fixture"))]
    let paths = storage::initialize()?;
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
    {
        Some("--iced-profile") => run_iced_profile(paths),
        _ => run_iced_main(paths),
    }
}

fn lock_installation(directory: &Path) -> anyhow::Result<(std::fs::File, InstanceGuard)> {
    let session =
        InstanceGuard::acquire_for_update()?.context("Закройте Campfire перед обновлением")?;
    let paths = storage::DataPaths::in_directory(directory)?;
    Ok((paths.lock_instance()?, session))
}

fn load_profile(
    directory: &Path,
) -> anyhow::Result<storage::LoadedJson<profile_settings::Settings>> {
    let (mut loaded, restore) = profile_settings::open_on_startup(directory)?;
    localization::select(&loaded.value.interface_language);
    match restore {
        ImportOutcome::Restored => loaded.notice = Some(tr!(iced_profile_restored).into()),
        ImportOutcome::KeptCurrent(notice) => loaded.notice = Some(notice),
        ImportOutcome::Idle => {}
    }
    Ok(loaded)
}

fn run_iced_profile(paths: storage::DataPaths) -> anyhow::Result<()> {
    let _instance_lock = paths.lock_instance()?;
    let loaded = load_profile(&paths.settings)?;
    campfire_presentation::run_profile_editor(
        loaded.value.identity_preferences(),
        profile_settings::JsonProfileStore(paths.settings),
        profile_copy(),
        loaded.value.appearance,
        loaded.notice,
        iced_activation(None),
    )
    .map_err(|error| anyhow::anyhow!("Не удалось открыть редактор профиля: {error}"))
}

fn run_iced_main(paths: storage::DataPaths) -> anyhow::Result<()> {
    use campfire_presentation::{MainWindowSetup, SavedRoom, SettingsSetup};
    use campfire_session::room_workspace::{self, DesktopRoomWorkspace};

    let _profile_lock = paths.lock_instance()?;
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
    let setup = MainWindowSetup {
        attachment_images: Arc::new(attachment_files.clone()),
        chat_media: Box::new(campfire_infrastructure::chat_media::PortableLibrary::new(
            paths.root.join("Media"),
        )),
        chat_web: Arc::new(campfire_platform::chat_web::DesktopChatWeb::new(
            paths.root.clone(),
        )),
        tray: Arc::new(DesktopTray::new()),
        overlay: loaded.value.game_overlay.clone(),
        global_shortcuts: loaded.value.global_shortcuts.clone(),
        show_call_chat: loaded.value.show_call_chat,
        overlay_platform: Arc::new(DesktopOverlay::default()),
        saved,
        notice: loaded.notice,
        local_avatar: local_avatar.clone(),
        participants_visible: loaded.value.show_members,
        call_streams_only: loaded.value.only_streams,
        notification_publisher: notifications.clone(),
        settings: SettingsSetup {
            identity: loaded.value.identity_preferences(),
            status: room_workspace::status_preferences(&loaded.value),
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
            ui: Arc::new(campfire_platform::desktop_ui::DesktopUi),
            copy: Arc::new(localization::DesktopCopy),
        },
    })?;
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
    .map_err(|error| anyhow::anyhow!("Не удалось открыть окно Campfire на Iced: {error}"))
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
