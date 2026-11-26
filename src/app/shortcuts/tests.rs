use super::Campfire;
use crate::{
    app::load_settings,
    global_shortcuts::{Action, Registration},
    storage::DataPaths,
    ui::window_preferences::WindowPreferences,
};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use winit::platform::windows::EventLoopBuilderExtWindows;

enum Stage {
    Start,
    WaitingHidden,
    Mute,
    Deafen,
    Done,
}
struct Fixture {
    app: Campfire,
    stage: Stage,
    ui_calls: usize,
    hidden_ui_calls: usize,
    started: Instant,
    report: Arc<Mutex<Option<Result<()>>>>,
}
impl Fixture {
    fn registration(&self) -> Result<&Registration> {
        self.app
            .global_shortcuts
            .as_ref()
            .map_err(|error| anyhow::anyhow!(error.clone()))
    }
    fn advance(&mut self, context: &egui::Context) -> Result<()> {
        match self.stage {
            Stage::WaitingHidden
                if !self.registration()?.is_visible()
                    && context.input(|input| input.viewport().visible() == Some(false)) =>
            {
                self.hidden_ui_calls = self.ui_calls;
                self.registration()?.post_synthetic_action(Action::Mute)?;
                self.stage = Stage::Mute;
            }
            Stage::WaitingHidden => {
                // eframe skips UI for minimized/occluded viewports. Visibility
                // alone is not its rendering gate on Windows.
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                context.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
            Stage::Mute if self.app.call.muted => {
                ensure!(
                    !self.registration()?.is_visible(),
                    "Mute restored the hidden window"
                );
                ensure!(
                    self.ui_calls == self.hidden_ui_calls,
                    "Mute waited for UI rendering"
                );
                self.registration()?.post_synthetic_action(Action::Deafen)?;
                self.stage = Stage::Deafen;
            }
            Stage::Deafen if self.app.call.deafened => {
                ensure!(
                    !self.registration()?.is_visible(),
                    "Deafen restored the hidden window"
                );
                ensure!(
                    self.ui_calls == self.hidden_ui_calls,
                    "Deafen waited for UI rendering"
                );
                ensure!(self.app.call.muted, "Deafen changed the microphone toggle");
                println!(
                    "Synthetic native hotkeys changed mute/deafen while hidden without another UI render"
                );
                self.app
                    .desktop
                    .as_ref()
                    .context("Missing tray integration")?
                    .request_fixture_exit();
                self.stage = Stage::Done;
            }
            _ => {}
        }
        ensure!(
            self.started.elapsed() < Duration::from_secs(10),
            "Hidden hotkey and tray exit check timed out"
        );
        Ok(())
    }
}
impl eframe::App for Fixture {
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        eframe::App::logic(&mut self.app, context, frame);
        if let Err(error) = self.advance(context) {
            *self.report.lock().unwrap() = Some(Err(error));
            self.app.exiting = true;
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    fn ui(&mut self, interface: &mut egui::Ui, _: &mut eframe::Frame) {
        self.ui_calls += 1;
        interface.label("Изолированная проверка глобальных клавиш");
        if matches!(self.stage, Stage::Start) {
            interface
                .ctx()
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            interface
                .ctx()
                .send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.stage = Stage::WaitingHidden;
        }
    }
    fn on_exit(&mut self, graphics: Option<&eframe::glow::Context>) {
        self.report.lock().unwrap().get_or_insert_with(|| {
            ensure!(
                matches!(self.stage, Stage::Done)
                    && self.app.exiting
                    && self.ui_calls == self.hidden_ui_calls
                    && !self.registration()?.is_visible(),
                "Tray exit did not complete while the application was hidden"
            );
            println!("Native tray exit completed while hidden without user input");
            Ok(())
        });
        eframe::App::on_exit(&mut self.app, graphics);
    }
}

#[test]
#[ignore = "Native isolated hidden-window hotkey callbacks; no keyboard injection or audio devices"]
fn hidden_window_global_audio_shortcuts_ui_fixture() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = DataPaths::initialize()?;
    let mut settings = load_settings(&paths.settings)?;
    settings.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    settings.value.close_to_tray = true;
    let preferences = WindowPreferences::load(&paths.settings)?;
    let result = Arc::new(Mutex::new(None));
    let report = result.clone();
    eframe::run_native(
        "Campfire — проверка скрытого окна",
        eframe::NativeOptions {
            persist_window: false,
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([420.0, 180.0])
                .with_active(false),
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, settings, preferences);
            for index in 0..2 {
                app.settings.global_shortcuts.entries[index].enabled = true;
                let mut found = false;
                for virtual_key in 0x7c..=0x87 {
                    let entry = &mut app.settings.global_shortcuts.entries[index];
                    entry.binding.virtual_key = virtual_key;
                    entry.binding.control = true;
                    entry.binding.alt = true;
                    entry.binding.shift = true;
                    let registration = app
                        .global_shortcuts
                        .as_mut()
                        .map_err(|error| anyhow::anyhow!(error.clone()))?;
                    registration.configure(&app.settings.global_shortcuts, None);
                    if registration.errors.is_empty() {
                        found = true;
                        break;
                    }
                }
                if !found {
                    return Err(anyhow::anyhow!("No free synthetic hotkey available").into());
                }
            }
            app.call.muted = false;
            app.call.deafened = false;
            Ok(Box::new(Fixture {
                app,
                stage: Stage::Start,
                ui_calls: 0,
                hidden_ui_calls: 0,
                started: Instant::now(),
                report,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Hidden-window fixture: {error}"))?;
    result
        .lock()
        .unwrap()
        .take()
        .context("Hidden-window fixture did not finish")?
}
