use super::*;
use crate::{
    app::load_settings,
    global_shortcuts::{Action, Registration},
    networking::room::{self, Event, Member, Presence},
    storage::DataPaths,
};
use anyhow::{Context, Result, ensure};
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible,
        WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    },
};
use winit::platform::windows::EventLoopBuilderExtWindows;

enum Stage {
    CheckDrag,
    Move,
    WaitingHidden,
    HideOverlay,
    StabilizeHidden(usize, Instant),
    ShowPending(HWND),
    CheckFocus(Instant, HWND),
    VerifyLive,
    LeaveCall,
}
impl Stage {
    fn label(&self) -> &'static str {
        match self {
            Self::CheckDrag => "native drag target",
            Self::Move => "position",
            Self::WaitingHidden => "hide main",
            Self::HideOverlay => "hide overlay",
            Self::StabilizeHidden(_, _) => "settle hidden windows",
            Self::ShowPending(_) => "show from logic",
            Self::CheckFocus(_, _) => "focus and live snapshot",
            Self::VerifyLive => "voice indicators with root hidden",
            Self::LeaveCall => "leave voice",
        }
    }
}
struct Fixture {
    app: Campfire,
    stage: Stage,
    members: Vec<Member>,
    interactive: bool,
    ui_calls: usize,
    hidden_ui_calls: usize,
    started: Instant,
    last_reported_stage: &'static str,
    result: Arc<Mutex<Option<Result<()>>>>,
}

impl Fixture {
    fn saved_position_is_applied(&self, context: &egui::Context) -> bool {
        let Some(layout) = &self.app.game_overlay.last_layout else {
            return false;
        };
        context
            .input(|input| {
                input
                    .raw
                    .viewports
                    .get(&viewport_id())
                    .and_then(|viewport| viewport.outer_rect)
            })
            .is_some_and(|rect| rect.min.distance(layout.origin) < 2.0)
    }

    fn registration(&self) -> Result<&Registration> {
        self.app
            .global_shortcuts
            .as_ref()
            .map_err(|error| anyhow::anyhow!(error.clone()))
    }
    fn advance(&mut self, context: &egui::Context) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(180),
            "Overlay fixture timed out"
        );
        let found = native::window();
        if self.last_reported_stage != self.stage.label() {
            println!(
                "Overlay checkpoint {}: position={:?}, native_found={}, {}",
                self.stage.label(),
                self.app.settings.game_overlay.position,
                found.is_some(),
                native::diagnostic_state()
            );
            self.last_reported_stage = self.stage.label();
        }
        let Some(window) = found else {
            return Ok(false);
        };
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
        let visible = unsafe { IsWindowVisible(window) }.as_bool();
        match self.stage {
            Stage::CheckDrag if visible && style & WS_EX_NOACTIVATE.0 != 0 => {
                let Some(snapshot) = self.app.game_overlay.presented.lock().unwrap().clone() else {
                    return Ok(false);
                };
                ensure!(
                    snapshot.participants.len() == self.members.len()
                        && snapshot.participants.iter().all(|participant| {
                            self.members.iter().any(|member| {
                                member.address.id.to_string() == participant.identity
                                    && member.presence.shows_speaking() == participant.speaking
                            })
                        }),
                    "Overlay indicators must match the voice roster even when local audio is newer"
                );
                if let Some(is_caption) = native::test_drag_caption(window) {
                    ensure!(
                        is_caption,
                        "The right side of the overlay header is not draggable"
                    );
                    self.stage = Stage::Move;
                }
            }
            Stage::Move
                if visible
                    && self.saved_position_is_applied(context)
                    && (!self.interactive
                        || self
                            .app
                            .settings
                            .game_overlay
                            .position
                            .is_some_and(|position| {
                                egui::Pos2::from(position).distance(egui::pos2(120.0, 100.0)) > 20.0
                            }))
                    && style & WS_EX_TRANSPARENT.0 == 0
                    && style & WS_EX_NOACTIVATE.0 != 0 =>
            {
                ensure!(style & WS_EX_TOPMOST.0 != 0, "Overlay is not topmost");
                let mut bounds = RECT::default();
                unsafe { GetWindowRect(window, &mut bounds) }?;
                let bounds = egui::Rect::from_min_max(
                    egui::pos2(bounds.left as f32, bounds.top as f32),
                    egui::pos2(bounds.right as f32, bounds.bottom as f32),
                );
                ensure!(
                    native::work_area(bounds).expand(1.0).contains_rect(bounds),
                    "Overlay extends outside the monitor: {bounds:?}"
                );
                if !self.interactive {
                    ensure!(
                        bounds.min.x > -49_000.0,
                        "Off-screen position was not recovered"
                    );
                    println!("Overlay recovered from an off-screen saved position: {bounds:?}");
                }
                self.app.save_settings();
                let saved = load_settings(&self.app.paths.settings)?.value;
                ensure!(
                    saved.game_overlay == self.app.settings.game_overlay,
                    "Overlay position was not saved"
                );
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                context.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.stage = Stage::WaitingHidden;
            }
            Stage::WaitingHidden
                if !self.registration()?.is_visible()
                    && context.input(|input| {
                        input.viewport().visible() == Some(false)
                            && input.viewport().minimized == Some(true)
                    }) =>
            {
                self.hidden_ui_calls = self.ui_calls;
                self.app.call.muted = true;
                self.registration()?
                    .post_synthetic_action(Action::Overlay)?;
                self.stage = Stage::HideOverlay;
            }
            Stage::WaitingHidden => {
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                context.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
            Stage::HideOverlay if !self.app.settings.game_overlay.enabled && !visible => {
                self.stage = Stage::StabilizeHidden(self.ui_calls, Instant::now());
            }
            Stage::StabilizeHidden(previous_calls, _) if self.ui_calls != previous_calls => {
                self.stage = Stage::StabilizeHidden(self.ui_calls, Instant::now());
            }
            Stage::StabilizeHidden(_, since) if since.elapsed() > Duration::from_millis(300) => {
                let foreground = unsafe { GetForegroundWindow() };
                self.hidden_ui_calls = self.ui_calls;
                self.registration()?
                    .post_synthetic_action(Action::Overlay)?;
                self.stage = Stage::ShowPending(foreground);
            }
            Stage::ShowPending(foreground) if self.app.settings.game_overlay.enabled => {
                ensure!(
                    self.ui_calls == self.hidden_ui_calls,
                    "Hidden-window hotkey waited for a UI render"
                );
                self.stage = Stage::CheckFocus(Instant::now(), foreground);
            }
            Stage::CheckFocus(started, foreground)
                if self.app.settings.game_overlay.enabled
                    && visible
                    && started.elapsed() > Duration::from_millis(500) =>
            {
                ensure!(
                    !self.registration()?.is_visible(),
                    "Overlay hotkey restored the main window"
                );
                ensure!(
                    unsafe { GetForegroundWindow() } == foreground,
                    "Showing the overlay stole keyboard focus"
                );
                ensure!(
                    style & WS_EX_NOACTIVATE.0 != 0
                        && style & WS_EX_TRANSPARENT.0 == 0
                        && style & WS_EX_TOPMOST.0 != 0,
                    "Overlay window flags were lost after reopening"
                );
                let rendered = self.app.game_overlay.presented.lock().unwrap().clone();
                ensure!(
                    rendered
                        .is_some_and(|snapshot| snapshot.muted && snapshot.participants.len() == 3),
                    "Hidden-root overlay did not render the new snapshot"
                );
                self.members[1].presence.speaking = false;
                self.members[2].presence.speaking = true;
                self.stage = Stage::VerifyLive;
            }
            Stage::VerifyLive => {
                let rendered = self.app.game_overlay.presented.lock().unwrap().clone();
                if rendered.is_some_and(|snapshot| {
                    snapshot
                        .participants
                        .iter()
                        .filter(|participant| participant.speaking)
                        .map(|participant| participant.identity.as_str())
                        .eq([self.members[2].address.id.to_string().as_str()])
                }) {
                    ensure!(
                        !self.registration()?.is_visible(),
                        "Voice refresh restored the root window"
                    );
                    self.app.call.in_voice = false;
                    self.stage = Stage::LeaveCall;
                }
            }
            Stage::LeaveCall if !visible => {
                println!(
                    "Overlay: draggable header, saved position, topmost, hidden-root hotkey and live voice updates passed; no audio devices opened"
                );
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}

impl eframe::App for Fixture {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.app.clear_color(visuals)
    }
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(context, frame);
        self.app.room.members.clone_from(&self.members);
        if matches!(self.stage, Stage::CheckDrag) {
            self.app.call.last_spoke = Instant::now();
        }
        self.app.update_game_overlay(context);
        match self.advance(context) {
            Ok(false) => {}
            outcome => {
                *self.result.lock().unwrap() = Some(outcome.map(|_| ()));
                self.app.exiting = true;
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
    fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(interface, frame);
        self.ui_calls = self.app.main_ui_frames;
    }
    fn on_exit(&mut self, graphics: Option<&eframe::glow::Context>) {
        if let Some(host) = self.app.room.handle.take() {
            host.stop_and_wait().unwrap();
        }
        self.app.on_exit(graphics);
    }
}

#[test]
#[ignore = "Native isolated overlay: drag its header; remaining checks are automatic, no microphone or screen capture"]
fn game_overlay_ui_fixture() -> Result<()> {
    run_fixture(true)
}

#[test]
#[ignore = "Automatic native overlay hide/show and focus check; no keyboard injection, audio devices or screen capture"]
fn hidden_window_game_overlay_ui_fixture() -> Result<()> {
    run_fixture(false)
}

fn run_fixture(interactive: bool) -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = DataPaths::initialize()?;
    let mut settings = load_settings(&paths.settings)?;
    settings.value.name = "Проверка оверлея".into();
    settings.value.friends.clear();
    settings.value.close_to_tray = false;
    settings.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    settings.value.game_overlay.enabled = true;
    settings.value.game_overlay.position = Some(if interactive {
        [120.0, 100.0]
    } else {
        [-50_000.0, 50_000.0]
    });
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let host = room::start_automatically_approved_fixture(
        paths.settings.clone(),
        "Проверка оверлея".into(),
        None,
        true,
    );
    let Event::Ready { invite, own_id } = host.events.recv_timeout(Duration::from_secs(10))? else {
        anyhow::bail!("Host did not become ready");
    };
    let result = Arc::new(Mutex::new(None));
    let report = result.clone();
    eframe::run_native(
        "Campfire — проверка оверлея",
        eframe::NativeOptions {
            persist_window: false,
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1120.0, 760.0])
                .with_active(false),
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, settings, preferences);
            app.room.id = Some(invite.room_id());
            app.room.name = "Тестовый звонок".into();
            app.room.own_id = own_id.clone();
            app.room.handle = Some(host);
            app.friends_page = false;
            app.voice_page = false;
            app.call.in_voice = true; // Deliberately no Audio object and no microphone.
            let members: Vec<_> = [
                (own_id.parse().unwrap(), "Вы", false),
                (
                    iroh::SecretKey::from_bytes(&[1; 32]).public(),
                    "Говорящий друг",
                    true,
                ),
                (
                    iroh::SecretKey::from_bytes(&[2; 32]).public(),
                    "Друг",
                    false,
                ),
            ]
            .into_iter()
            .map(|(identity, name, speaking)| Member {
                structured_calls: true,
                name: name.into(),
                address: iroh::EndpointAddr::new(identity),
                contact: None,
                presence: Presence {
                    voice: true,
                    voice_channel: Some(crate::voice_channels::VoiceChannel::General),
                    speaking,
                    ..Default::default()
                },
            })
            .collect();
            app.room.members.clone_from(&members);
            app.settings.global_shortcuts.overlay.enabled = true;
            let mut configured = false;
            for virtual_key in 0x7c..=0x87 {
                app.settings.global_shortcuts.overlay.binding = crate::global_shortcuts::Binding {
                    virtual_key,
                    control: true,
                    alt: true,
                    shift: true,
                };
                let registration = app
                    .global_shortcuts
                    .as_mut()
                    .map_err(|error| anyhow::anyhow!(error.clone()))?;
                registration.configure(&app.settings.global_shortcuts, None);
                if registration.errors.is_empty() {
                    configured = true;
                    break;
                }
            }
            if !configured {
                return Err(anyhow::anyhow!("No free synthetic hotkey").into());
            }
            Ok(Box::new(Fixture {
                app,
                stage: if interactive {
                    Stage::Move
                } else {
                    Stage::CheckDrag
                },
                members,
                interactive,
                ui_calls: 0,
                hidden_ui_calls: 0,
                started: Instant::now(),
                last_reported_stage: "",
                result: report,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Overlay fixture: {error}"))?;
    result
        .lock()
        .unwrap()
        .take()
        .context("Overlay scenario did not finish")?
}
