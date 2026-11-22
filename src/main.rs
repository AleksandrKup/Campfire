#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod application_shortcuts;
#[cfg(test)]
mod attachment_fixture;
mod build_info;
mod call_states;
mod chat;
mod chat_drafts;
#[cfg(windows)]
mod desktop_integration;
#[cfg(target_os = "linux")]
#[path = "desktop_integration/linux.rs"]
mod desktop_integration;
mod desktop_notifications;
mod diagnostics;
mod file_drop;
mod game_activity;
mod global_shortcuts;
mod history;
#[cfg(test)]
mod load_profile;
mod media;
mod missed_calls;
mod network_resume;
mod networking;
mod notification_sounds;
#[cfg(test)]
mod parser_mutations;
mod platform_files;
mod portable_update;
#[cfg(test)]
mod process_resources;
mod profile_avatar;
mod profile_backup;
mod profile_import;
mod profile_keys;
mod profile_presence;
mod read_markers;
mod steam;
mod storage;
mod storage_usage;
mod talk_shortcut;
mod third_party_notices;
mod ui;
mod voice_channels;
#[cfg(all(test, windows))]
mod voice_probe;
#[cfg(test)]
mod voice_timing_fixture;

fn main() {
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
    if portable_update::run_command()? {
        return Ok(());
    }
    let Some(_session_instance) = desktop_integration::InstanceGuard::acquire()? else {
        return Ok(());
    };
    run_interface(storage::DataPaths::initialize()?)
}

fn run_interface(paths: storage::DataPaths) -> anyhow::Result<()> {
    let _instance_lock = paths.lock_instance()?;
    profile_keys::resume(&paths.settings)?;
    let restored_profile = profile_import::apply_pending(&paths.settings)?;
    let mut loaded_settings = app::load_settings(&paths.settings)?;
    match restored_profile {
        profile_import::ImportOutcome::Restored => loaded_settings.notice = Some("Профиль восстановлен из резервной копии. Прежние настройки и ключи сохранены в Settings/Recovery.".into()),
        profile_import::ImportOutcome::KeptCurrent(notice) => loaded_settings.notice = Some(notice),
        profile_import::ImportOutcome::Idle => {}
    }
    let window_preferences = ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    #[cfg(not(test))]
    portable_update::remove_installer(&paths.root);
    let options = eframe::NativeOptions {
        persist_window: false,
        persistence_path: Some(paths.settings.join("interface.ron")),
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Campfire")
            .with_drag_and_drop(true)
            .with_maximized(window_preferences.is_maximized())
            .with_icon(std::sync::Arc::new(eframe::egui::IconData {
                rgba: include_bytes!("../assets/Campfire.rgba").to_vec(),
                width: 64,
                height: 64,
            }))
            .with_inner_size([1380.0, 900.0])
            .with_min_inner_size([1000.0, 650.0]),
        ..Default::default()
    };
    #[cfg(test)]
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(configure_test_event_loop)),
        ..options
    };
    eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation_context| {
            Ok(Box::new(app::Campfire::new(
                creation_context,
                paths,
                loaded_settings,
                window_preferences,
            )))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Не удалось открыть окно: {error}"))
}

#[cfg(test)]
fn configure_test_event_loop(builder: &mut winit::event_loop::EventLoopBuilder<eframe::UserEvent>) {
    #[cfg(windows)]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        builder.with_any_thread(true);
    }
    #[cfg(target_os = "linux")]
    {
        use winit::platform::{wayland::EventLoopBuilderExtWayland, x11::EventLoopBuilderExtX11};
        EventLoopBuilderExtX11::with_any_thread(builder, true);
        EventLoopBuilderExtWayland::with_any_thread(builder, true);
    }
}

#[cfg(test)]
#[test]
#[ignore = "Explicit isolated GUI fixture; opens a native test window"]
fn isolated_portable_ui_fixture() -> anyhow::Result<()> {
    validate_ui_fixture_directory()?;
    networking::relay_fixture::initialize_isolated_gui()?;
    let paths = storage::DataPaths::initialize()?;
    let timing_origin = std::time::Instant::now();
    let voice_timing = voice_timing_fixture::start(&paths, timing_origin)?;
    let render_timing = media::video_gl::timing_fixture::start(&paths, timing_origin)?;
    let reconnect_trace = networking::reconnect_fixture::start(&paths, timing_origin)?;
    let result = run_interface(paths);
    let voice_export = voice_timing.map_or(Ok(()), voice_timing_fixture::Recording::finish);
    let render_export =
        render_timing.map_or(Ok(()), media::video_gl::timing_fixture::Recording::finish);
    let reconnect_export =
        reconnect_trace.map_or(Ok(()), networking::reconnect_fixture::Recording::finish);
    voice_export?;
    render_export?;
    reconnect_export?;
    result
}
#[cfg(test)]
fn validate_ui_fixture_directory() -> anyhow::Result<()> {
    let executable = std::env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| anyhow::anyhow!("No test executable directory"))?
        .canonicalize()?;
    let fixture_root = option_env!("CAMPFIRE_TEST_RUNNER_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/ui-fixtures")
        })
        .canonicalize()?;
    anyhow::ensure!(
        ["slot-1", "slot-2"]
            .iter()
            .any(|slot| directory == fixture_root.join(slot)),
        "UI tests must run from one of the two permanent test slots"
    );
    Ok(())
}
