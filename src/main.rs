#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod media;
mod networking;
#[cfg(test)]
use media::voice_codec;
use media::{audio, desktop_audio, microphone_check, screen, video, video_gl};
use networking::room as network;
use networking::{contacts, files};
mod voice_activation;
mod app;
mod application_shortcuts;
#[cfg(test)]
mod attachment_fixture;
mod call_states;
mod chat_drafts;
mod chat_formatting;
mod chat_layout;
mod chat_media;
mod chat_replies;
mod chat_search;
mod connection_status;
mod desktop_integration;
mod diagnostics;
mod file_drop;
mod file_transfer;
mod friend_views;
mod fullscreen_controls;
mod interface_motion;
mod message_time;
mod missed_calls;
mod notification_sounds;
mod panel_widths;
mod profile_card;
mod room_views;
mod settings_ui;
mod steam;
mod storage;
mod talk_shortcut;
mod ui_bits;
#[cfg(test)]
mod voice_probe;
mod window_preferences;

fn main() {
    if let Err(error) = launch() {
        eprintln!("Campfire: {error:#}");
        let _ = rfd::MessageDialog::new()
            .set_title("Campfire — ошибка")
            .set_description(format!("{error:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    }
}

fn launch() -> anyhow::Result<()> {
    let Some(_session_instance) = desktop_integration::InstanceGuard::acquire()? else {
        return Ok(());
    };
    run_interface(storage::DataPaths::initialize()?)
}

fn run_interface(paths: storage::DataPaths) -> anyhow::Result<()> {
    let _instance_lock = paths.lock_instance()?;
    let loaded_settings = app::load_settings(&paths.settings)?;
    let window_preferences = window_preferences::WindowPreferences::load(&paths.settings)?;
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
    let options = {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        let mut options = options;
        options.event_loop_builder = Some(Box::new(|builder| {
            builder.with_any_thread(true);
        }));
        options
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
#[test]
#[ignore = "Explicit isolated GUI fixture; opens a native test window"]
fn isolated_portable_ui_fixture() -> anyhow::Result<()> {
    validate_ui_fixture_directory()?;
    run_interface(storage::DataPaths::initialize()?)
}
#[cfg(test)]
fn validate_ui_fixture_directory() -> anyhow::Result<()> {
    let executable = std::env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| anyhow::anyhow!("No test executable directory"))?
        .canonicalize()?;
    let fixture_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/ui-fixtures")
        .canonicalize()?;
    anyhow::ensure!(
        directory.starts_with(&fixture_root) && directory != fixture_root,
        "UI test executable must be copied into this checkout target/ui-fixtures/<name>"
    );
    Ok(())
}
