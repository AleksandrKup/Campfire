use super::*;
use crate::app::load_settings;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct Fixture {
    app: Campfire,
    copy: PathBuf,
    original: PathBuf,
    cancelled: bool,
    had_confirmation: bool,
    completed: Arc<AtomicBool>,
}
impl eframe::App for Fixture {
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        let confirmation = self.app.storage_state.confirmation.is_some();
        if self.had_confirmation
            && !confirmation
            && self.app.storage_state.job.is_none()
            && self.copy.exists()
        {
            self.cancelled = true;
        }
        self.had_confirmation = confirmation;
        self.app.logic(context, frame);
        if !self.copy.exists() && self.app.storage_state.job.is_none() {
            assert!(
                self.cancelled,
                "Cancel the first deletion before confirming the second"
            );
            assert_eq!(std::fs::read(&self.original).unwrap(), b"keep original");
            assert!(!self.app.chat.downloaded.contains_key("fixture"));
            self.completed.store(true, Ordering::SeqCst);
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(interface, frame);
    }
    fn on_exit(&mut self, graphics: Option<&eframe::glow::Context>) {
        self.app.on_exit(graphics);
    }
}

#[test]
#[ignore = "Explicit disposable storage GUI: cancel, then delete only the synthetic copied file"]
fn storage_manager_ui_fixture() -> anyhow::Result<()> {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::DataPaths::initialize()?;
    let mut loaded = load_settings(&paths.settings)?;
    loaded.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    loaded.value.close_to_tray = false;
    loaded.value.friends.clear();
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let directory = paths.files.join("Received/fixture");
    std::fs::create_dir_all(&directory)?;
    let copy = directory.join("file_synthetic_copy.bin");
    std::fs::write(&copy, vec![7; 128 * 1024])?;
    let original = paths.files.join("synthetic_original.bin");
    std::fs::write(&original, b"keep original")?;
    let completed = Arc::new(AtomicBool::new(false));
    let observed = completed.clone();
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_title("Campfire — тест памяти")
            .with_inner_size([1100.0, 820.0]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, loaded, preferences);
            app.settings_dialog = true;
            app.settings_page = crate::ui::settings::SettingsPage::Storage;
            app.chat.downloaded.insert("fixture".into(), copy.clone());
            app.refresh_storage_usage();
            Ok(Box::new(Fixture {
                app,
                copy,
                original,
                cancelled: false,
                had_confirmation: false,
                completed: observed,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Storage fixture: {error}"))?;
    anyhow::ensure!(
        completed.load(Ordering::SeqCst),
        "Cancel once and confirm deletion before closing"
    );
    println!(
        "Storage GUI: cancelled once, removed only the disposable copy, preserved the synthetic original and invalidated the open-file cache"
    );
    Ok(())
}
