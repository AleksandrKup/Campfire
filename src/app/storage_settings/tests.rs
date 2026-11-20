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

fn event_from(job: &Job) -> Event {
    let started = std::time::Instant::now();
    loop {
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        if let Some(event) = job.poll() {
            return event;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn removing_a_partial_keeps_the_completed_copy_and_its_cached_actions() {
    use crate::networking::files::progress::TransferProgress;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "storage-cache-{}",
            crate::networking::room::random_id()
        ));
    let data = root.join("DataCampfire");
    let directory = data.join("Files/Received/attachment");
    std::fs::create_dir_all(&directory).unwrap();
    let complete = directory.join("file_complete.bin");
    let partial = directory.join(format!(".download-v1-{}.part", "a".repeat(64)));
    std::fs::write(&complete, b"finished").unwrap();
    std::fs::write(&partial, b"prefix").unwrap();
    let scan = Job::scan(data.clone()).unwrap();
    let Event::Scanned(usage) = event_from(&scan) else {
        panic!("Scan failed");
    };
    drop(scan);
    let mut chat = crate::app::chat::ChatState::new(data.join("Settings/Media"));
    chat.downloaded
        .insert("attachment".into(), complete.clone());
    chat.file_verifications.insert(
        "attachment".into(),
        crate::ui::file_transfer::VerificationStatus::Valid { checked_at: 1 },
    );
    let progress = Arc::new(TransferProgress::new(8));
    progress.complete();
    chat.downloads.insert("attachment".into(), progress);
    for partial_copy in [true, false] {
        let copy = usage
            .copies
            .iter()
            .find(|copy| copy.is_partial() == partial_copy)
            .unwrap()
            .clone();
        let job = Job::remove(data.clone(), copy).unwrap();
        let Event::Removed {
            attachment_id,
            path,
            ..
        } = event_from(&job)
        else {
            panic!("Removal failed");
        };
        drop(job);
        assert_eq!(chat.forget_local_copy(&attachment_id, &path), !partial_copy);
        if partial_copy {
            assert_eq!(path, partial);
            assert_eq!(chat.downloaded.get("attachment"), Some(&complete));
            assert!(chat.file_verifications.contains_key("attachment"));
            assert!(chat.downloads.contains_key("attachment"));
            assert_eq!(std::fs::read(&complete).unwrap(), b"finished");
        } else {
            assert_eq!(path, complete);
            assert!(!chat.downloaded.contains_key("attachment"));
            assert!(!chat.file_verifications.contains_key("attachment"));
            assert!(!chat.downloads.contains_key("attachment"));
        }
    }
    drop(chat);
    std::fs::remove_dir_all(root).unwrap();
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
