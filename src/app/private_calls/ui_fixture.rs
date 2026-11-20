use super::super::{Action, Campfire, SavedRoom, load_settings};
use crate::{
    networking::room::{self, Event, Invite},
    storage::DataPaths,
};
use anyhow::{Result, ensure};
use eframe::egui;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use winit::platform::windows::EventLoopBuilderExtWindows;

struct Fixture {
    application: Campfire,
    private_invite: Invite,
    report: Arc<Mutex<Option<Result<(), String>>>>,
}
impl Fixture {
    fn verify(&mut self, context: &egui::Context) -> Result<()> {
        let identity = iroh::SecretKey::generate();
        let public = Invite::create(identity.public().into(), "x".repeat(43), &identity)?;
        let public_code = public.encode()?;
        self.application.settings.last_invite = public_code.clone();
        self.application.settings.rooms = vec![SavedRoom {
            name: "Saved room".into(),
            invite: public_code.clone(),
            id: public.room_id(),
        }];
        self.application.room.private_call = true;
        self.application.room.name = "Приватный звонок".into();
        self.application.room.id = Some(self.private_invite.room_id());
        self.application.remember_invitation(&self.private_invite)?;
        ensure!(
            self.application.settings.last_invite == public_code
                && self.application.settings.rooms.len() == 1,
            "Private call replaced saved room"
        );
        ensure!(
            self.application.room.invite_output == self.private_invite.encode()?,
            "Private call lost its active invitation"
        );
        let commands = self
            .application
            .room
            .handle
            .as_ref()
            .unwrap()
            .commands
            .clone();
        self.application.call.in_voice = true; // No Audio object: this fixture never opens a microphone.
        self.application.actions.push(Action::EndCall);
        self.application.apply_actions(context);
        ensure!(
            !self.application.call.in_voice
                && !self.application.room.private_call
                && self.application.room.id.is_none()
                && self.application.room.handle.is_none(),
            "Hangup kept a private room active"
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while !commands.is_closed() {
            ensure!(Instant::now() < deadline, "Private transport did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
        self.application.save_settings();
        let restored = load_settings(&self.application.paths.settings)?;
        ensure!(
            restored.value.last_invite == public_code
                && restored.value.rooms.len() == 1
                && restored.value.rooms[0].id == public.room_id(),
            "Private call was restored as a saved room"
        );
        Ok(())
    }
}
impl eframe::App for Fixture {
    fn ui(&mut self, interface: &mut egui::Ui, _: &mut eframe::Frame) {
        let pending = self.report.lock().unwrap().is_none();
        if pending {
            let result = self
                .verify(interface.ctx())
                .map_err(|error| format!("{error:#}"));
            *self.report.lock().unwrap() = Some(result);
        }
        interface
            .ctx()
            .send_viewport_cmd(egui::ViewportCommand::Close);
    }
}
#[test]
#[ignore = "Automatic native private-call hangup and saved-room preservation; no microphone or screen capture"]
fn private_call_lifecycle_ui_fixture() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = DataPaths::initialize()?;
    let mut settings = load_settings(&paths.settings)?;
    settings.value.last_invite.clear();
    settings.value.rooms.clear();
    settings.value.friends.clear();
    settings.value.close_to_tray = false;
    settings.value.game_overlay.enabled = false;
    settings.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let guest = iroh::SecretKey::generate().public();
    let host = room::start_private_call(
        paths.settings.clone(),
        "Native private call".into(),
        std::collections::BTreeSet::from([guest]),
        true,
    );
    let Event::Ready { invite, .. } = host.events.recv_timeout(Duration::from_secs(10))? else {
        anyhow::bail!("Private host did not start");
    };
    let report = Arc::new(Mutex::new(None));
    let output = report.clone();
    eframe::run_native(
        "Campfire — проверка приватного звонка",
        eframe::NativeOptions {
            persist_window: false,
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([800.0, 500.0])
                .with_active(false),
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |creation| {
            let mut application = Campfire::new(creation, paths, settings, preferences);
            application.room.handle = Some(host);
            Ok(Box::new(Fixture {
                application,
                private_invite: invite,
                report,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    output
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| anyhow::anyhow!("Native fixture did not run"))?
        .map_err(anyhow::Error::msg)
}
