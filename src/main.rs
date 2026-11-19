#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod call_states;
mod chat_drafts;
mod contacts;
mod desktop_audio;
mod desktop_integration;
mod files;
mod friend_views;
mod message_time;
mod network;
mod notification_sounds;
mod panel_widths;
mod screen;
mod steam;
mod storage;
mod talk_shortcut;
mod ui_bits;
mod video;
mod video_gl;
mod video_wire;
mod voice_buffer;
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
    let paths = storage::DataPaths::initialize()?;
    let _instance_lock = paths.lock_instance()?;
    let loaded_settings = app::load_settings(&paths.settings)?;
    let window_preferences = window_preferences::WindowPreferences::load(&paths.settings)?;
    let options = eframe::NativeOptions {
        persist_window: false,
        persistence_path: Some(paths.settings.join("interface.ron")),
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Campfire")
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
