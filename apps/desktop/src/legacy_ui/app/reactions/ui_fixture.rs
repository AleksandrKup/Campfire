use super::*;
use crate::app::load_settings;
use crate::chat::reactions::{ReactionBook, ReactionEmoji};
use crate::networking::room::{self, Event, RoomHandle};
use eframe::egui;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

fn wait_event(handle: &RoomHandle, accept: impl Fn(&Event) -> bool) -> anyhow::Result<Event> {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        if let Ok(event) = handle.events.recv_timeout(Duration::from_millis(100))
            && accept(&event)
        {
            return Ok(event);
        }
    }
    anyhow::bail!("Тестовое соединение не готово");
}

struct Fixture {
    app: Campfire,
    peer: RoomHandle,
    remote: ReactionBook,
    target: MessageKey,
    started: Instant,
    completed: Arc<AtomicBool>,
}

impl eframe::App for Fixture {
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(context, frame);
        while let Ok(event) = self.peer.events.try_recv() {
            if let Event::Reaction { actor, change } = event {
                self.remote.set(&actor, &change).unwrap();
            }
        }
        let own_id = &self.app.room.own_id;
        if [ReactionEmoji::Fire, ReactionEmoji::Heart]
            .iter()
            .all(|emoji| {
                self.app
                    .chat
                    .reactions
                    .book
                    .contains(&self.target, *emoji, own_id)
                    && self.remote.contains(&self.target, *emoji, own_id)
            })
        {
            let known = std::collections::HashSet::from([self.target.clone()]);
            let saved = self
                .app
                .history_storage
                .load_reactions_matching(self.app.room.id.as_deref().unwrap(), &|key| {
                    known.contains(key)
                })
                .unwrap();
            assert_eq!(
                saved
                    .book
                    .actors(&self.target, ReactionEmoji::Fire)
                    .unwrap()
                    .len(),
                2
            );
            assert_eq!(
                saved
                    .book
                    .actors(&self.target, ReactionEmoji::Heart)
                    .unwrap()
                    .len(),
                1
            );
            self.completed.store(true, Ordering::Relaxed);
            println!(
                "GUI: own Fire via existing chip and Heart via menu; peer received both; journal reload counts 2/1"
            );
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.started.elapsed() > Duration::from_secs(180) {
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(interface, frame);
    }
    fn on_exit(&mut self, graphics: Option<&eframe::glow::Context>) {
        if let Some(host) = self.app.room.handle.take() {
            host.stop_and_wait().unwrap();
        }
        self.peer.stop_and_wait().unwrap();
        self.app.on_exit(graphics);
    }
}

#[test]
#[ignore = "Explicit two-node reaction GUI fixture; no microphone or screen capture"]
fn message_reactions_ui_fixture() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::initialize()?;
    let mut loaded = load_settings(&paths.settings)?;
    loaded.value.name = "Проверка реакций".into();
    loaded.value.friends.clear();
    loaded.value.close_to_tray = false;
    loaded.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let host = room::start_automatically_approved_fixture(
        paths.settings.clone(),
        loaded.value.name.clone(),
        None,
        true,
    );
    let Event::Ready { invite, own_id } =
        wait_event(&host, |event| matches!(event, Event::Ready { .. }))?
    else {
        unreachable!()
    };
    let peer_settings = paths.settings.join("FixturePeer");
    std::fs::create_dir_all(&peer_settings)?;
    let peer = room::start_automatically_approved_fixture(
        peer_settings,
        "Друг".into(),
        Some(invite.clone()),
        true,
    );
    wait_event(&peer, |event| matches!(event, Event::Ready { .. }))?;
    wait_event(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    )?;
    host.commands.blocking_send(Command::Text {
        channel: Default::default(),
        text: "Добавьте 🔥 через счётчик и ❤ через меню сообщения".into(),
        media: None,
        reply_to: None,
    })?;
    let Event::Message(message) = wait_event(&peer, |event| matches!(event, Event::Message(_)))?
    else {
        unreachable!()
    };
    let target = MessageKey::from(&message);
    peer.commands
        .blocking_send(Command::Reaction(ReactionChange {
            target: target.clone(),
            emoji: ReactionEmoji::Fire,
            enabled: true,
        }))?;
    let completed = Arc::new(AtomicBool::new(false));
    let result = completed.clone();
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_title("Campfire — проверка реакций")
            .with_inner_size([1280.0, 820.0]),
        event_loop_builder: Some(Box::new(crate::configure_test_event_loop)),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, loaded, preferences);
            let room_id = invite.room_id();
            app.room.id = Some(room_id.clone());
            app.room.own_id = own_id;
            app.room.name = "Проверка реакций".into();
            app.room.invite_output = invite.encode().unwrap();
            app.remember_invitation(&invite).unwrap();
            app.room.handle = Some(host.into());
            app.friends_page = false;
            app.voice_page = false;
            app.load_room_history(&room_id);
            Ok(Box::new(Fixture {
                app,
                peer,
                remote: Default::default(),
                target,
                started: Instant::now(),
                completed,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Native reaction fixture: {error}"))?;
    anyhow::ensure!(
        result.load(Ordering::Relaxed),
        "Сценарий реакций не завершён"
    );
    Ok(())
}
