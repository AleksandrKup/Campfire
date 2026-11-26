mod iced_copy;
mod room_notice;
mod settings_copy;

use iced_copy::{main_window_copy, profile_copy};

use crate::{
    build_info, desktop_integration, media, portable_update, profile_import, profile_keys,
    profile_settings, storage,
};
use campfire_application::profile::{Language, Preferences};
use std::path::Path;

pub(crate) fn run() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == "--build-info")
    {
        println!("{}", build_info::MANIFEST);
        return;
    }
    if media::codec_process::is_worker() {
        std::process::exit(if media::codec_process::serve().is_ok() {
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
            let _ = rfd::MessageDialog::new()
                .set_title("Campfire — ошибка")
                .set_description(format!("{error:#}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
        std::process::exit(1);
    }
}

fn launch() -> anyhow::Result<()> {
    #[cfg(feature = "ui-fixture")]
    {
        crate::validate_ui_fixture_directory()?;
        anyhow::ensure!(
            std::env::var_os("CAMPFIRE_TEST_PROFILE").is_some(),
            "Тестовому окну нужен отдельный профиль CAMPFIRE_TEST_PROFILE"
        );
    }
    if !cfg!(feature = "ui-fixture") && portable_update::run_command()? {
        return Ok(());
    }
    let _session_instance = if cfg!(feature = "ui-fixture") {
        None
    } else {
        let Some(instance) = desktop_integration::InstanceGuard::acquire()? else {
            return Ok(());
        };
        Some(instance)
    };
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

fn load_profile(
    directory: &Path,
) -> anyhow::Result<storage::LoadedJson<profile_settings::Settings>> {
    profile_keys::resume(directory)?;
    let restored_profile = profile_import::apply_pending(directory)?;
    let mut loaded_settings = profile_settings::load(directory)?;
    match restored_profile {
        profile_import::ImportOutcome::Restored => loaded_settings.notice = Some("Профиль восстановлен из резервной копии. Прежние настройки и ключи сохранены в Settings/Recovery.".into()),
        profile_import::ImportOutcome::KeptCurrent(notice) => loaded_settings.notice = Some(notice),
        profile_import::ImportOutcome::Idle => {}
    }
    Ok(loaded_settings)
}

fn run_iced_profile(paths: storage::DataPaths) -> anyhow::Result<()> {
    let _instance_lock = paths.lock_instance()?;
    let loaded = load_profile(&paths.settings)?;
    campfire_presentation::run_profile_editor(
        editor_preferences(&loaded.value),
        profile_settings::JsonProfileStore(paths.settings),
        profile_copy(),
        loaded.notice,
        iced_activation(None),
    )
    .map_err(|error| anyhow::anyhow!("Не удалось открыть редактор профиля: {error}"))
}

fn editor_preferences(settings: &profile_settings::Settings) -> Preferences {
    Preferences {
        name: settings.name.clone(),
        language: match settings.interface_language.as_str() {
            "en" => Language::English,
            _ => Language::Russian,
        },
    }
}

fn run_iced_main(paths: storage::DataPaths) -> anyhow::Result<()> {
    use campfire_presentation::{MainWindowSetup, SavedRoom, SettingsSetup};
    use campfire_session::room_workspace::{self, DesktopRoomWorkspace};

    let _profile_lock = paths.lock_instance()?;
    let mut loaded = load_profile(&paths.settings)?;
    #[cfg(not(test))]
    portable_update::remove_installer(&paths.root);
    crate::localization::select(&loaded.value.interface_language);
    loaded
        .value
        .fill_missing_steam_profile(crate::localization::tr!(friend), |include_avatar| {
            // The fixture keeps the default name fallback without reading the operator's Steam profile.
            if cfg!(any(test, feature = "ui-fixture")) {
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
    let history = crate::history::start(paths.chats.clone());
    let local_avatar = loaded
        .value
        .avatar
        .as_ref()
        .and_then(|avatar| avatar.display_avatar());
    let notifications = std::sync::Arc::new(
        campfire_infrastructure::notifications::DesktopNotifications::new(!cfg!(any(
            test,
            feature = "ui-fixture"
        ))),
    );
    let setup = MainWindowSetup {
        tray: std::sync::Arc::new(desktop_integration::DesktopTray::new()),
        overlay: loaded.value.game_overlay.clone(),
        global_shortcuts: loaded.value.global_shortcuts.clone(),
        show_call_chat: loaded.value.show_call_chat,
        overlay_platform: std::sync::Arc::new(crate::game_overlay::DesktopOverlay::default()),
        saved,
        notice: loaded.notice,
        local_avatar: local_avatar.clone(),
        participants_visible: loaded.value.show_members,
        call_streams_only: loaded.value.only_streams,
        notification_publisher: notifications.clone(),
        settings: SettingsSetup {
            identity: editor_preferences(&loaded.value),
            status: room_workspace::status_preferences(&loaded.value),
            interface: room_workspace::interface_preferences(&loaded.value),
            voice: room_workspace::read_voice_preferences(&loaded.value),
            network: room_workspace::read_network_preferences(&loaded.value),
            notifications: room_workspace::read_notification_preferences(&loaded.value),
            storage: Box::new(campfire_infrastructure::storage_usage::Workspace::start(
                paths.root.clone(),
            )?),
            profile_copy: profile_copy(),
            build_information: build_info::information,
            license_catalog: crate::third_party_notices::catalog,
        },
        copy_for_language: main_window_copy,
        screen_share: room_workspace::screen_share::preferences(&loaded.value),
        history_search: Box::new(
            campfire_infrastructure::history::rooms::FilesystemHistorySearch::new(history.clone()),
        ),
    };
    let report_exporter = build_info::report_exporter(paths.settings.clone());
    let retention =
        campfire_infrastructure::history::rooms::JsonRetentionSettings(paths.settings.clone());
    let attachment_files =
        campfire_infrastructure::attachments::LocalAttachments::new(paths.files.clone());
    let media = std::sync::Arc::new(crate::networking::room_workspace::DesktopMedia::default());
    let live_frames = std::sync::Arc::new(media.frames.clone());
    let workspace = DesktopRoomWorkspace::new(room_workspace::Setup {
        paths,
        settings: loaded.value,
        history,
        attachment_files,
        retention_settings: Box::new(retention),
        local_avatar,
        identity_store: std::sync::Arc::new(
            campfire_infrastructure::profile_keys::PortableIdentityStore,
        ),
        platform: crate::networking::room_workspace::platform(media),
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
    notifications: Option<
        std::sync::Arc<campfire_infrastructure::notifications::DesktopNotifications>,
    >,
) -> campfire_presentation::WindowActivation {
    let native = desktop_integration::NativeActivation::default();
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
