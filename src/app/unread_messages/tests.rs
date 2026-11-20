use super::super::{Campfire, SavedRoom, load_settings};
use crate::networking::room::ChatMessage;
use eframe::egui;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

enum Phase {
    ScrollToBottom,
    LoseFocus,
    ReturnFocus,
    Complete,
}

struct UnreadFixture {
    app: Campfire,
    phase: Phase,
    background_frames: usize,
    submitted: Arc<AtomicBool>,
    started: Instant,
}

fn fixture_message(index: usize, author: &str) -> ChatMessage {
    ChatMessage {
        attachments: Vec::new(),
        channel: crate::chat::channels::TextChannel::General,
        revision: None,
        id: format!("message-{index:04}"),
        author: author.into(),
        name: "Игрок".into(),
        text: format!("Сообщение {index}: проверка непрочитанных и прокрутки"),
        timestamp: 1_800_000_000,
        attachment: None,
        media: None,
        reply_to: None,
    }
}

impl eframe::App for UnreadFixture {
    fn ui(&mut self, interface: &mut egui::Ui, _: &mut eframe::Frame) {
        assert!(
            self.started.elapsed() < Duration::from_secs(180),
            "Unread UI fixture timed out"
        );
        self.app.draw_room_rail(interface);
        egui::CentralPanel::default().show(interface, |interface| {
            interface.label(match self.phase {
                Phase::ScrollToBottom => {
                    "Прокрутите чат вниз. Затем появится отдельное тестовое окно."
                }
                Phase::LoseFocus => "Проверка фонового получения…",
                Phase::ReturnFocus => {
                    "В фоне получены три сообщения. Вернитесь в чат и прокрутите вниз."
                }
                Phase::Complete => "Проверка завершена",
            });
            self.app.draw_chat(interface);
        });
        self.app.apply_actions(interface.ctx());
        let room_id = self.app.room.id.clone().unwrap();
        let count = self.app.settings.read_markers.count(&room_id);
        let focused = interface.input(|input| input.focused);
        match self.phase {
            Phase::ScrollToBottom if count == 0 => {
                println!("Focused chat reached the bottom and read 50 messages");
                self.phase = Phase::LoseFocus;
            }
            Phase::LoseFocus if !focused => {
                let friend = iroh::SecretKey::from_bytes(&[2; 32]).public().to_string();
                for index in 200..204 {
                    let author = if index == 203 {
                        &self.app.room.own_id
                    } else {
                        &friend
                    };
                    let message = fixture_message(index, author);
                    self.app.settings.read_markers.receive(
                        &room_id,
                        &message,
                        &self.app.room.own_id,
                    );
                    self.app.chat.messages.push(message);
                }
                assert_eq!(self.app.settings.read_markers.count(&room_id), 3);
                self.phase = Phase::ReturnFocus;
            }
            Phase::ReturnFocus if !focused => {
                assert_eq!(count, 3, "Background chat was marked read");
                self.background_frames += 1;
                if self.background_frames == 3 {
                    println!(
                        "Three incoming messages stayed unread across unfocused frames; own message excluded"
                    );
                }
            }
            Phase::ReturnFocus if focused && count == 0 => {
                assert!(
                    self.background_frames >= 3,
                    "Return focus after the background check"
                );
                assert!(self.app.call.audio.is_none());
                self.app.save_settings();
                self.submitted.store(true, Ordering::SeqCst);
                self.phase = Phase::Complete;
                println!(
                    "Focused chat reached the visible bottom again and persisted the room marker"
                );
                interface.ctx().send_viewport_cmd_to(
                    egui::ViewportId::from_hash_of("unread_focus_fixture"),
                    egui::ViewportCommand::Close,
                );
                interface
                    .ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Close);
            }
            _ => {}
        }
        if matches!(self.phase, Phase::LoseFocus | Phase::ReturnFocus) {
            interface.ctx().show_viewport_deferred(
                egui::ViewportId::from_hash_of("unread_focus_fixture"),
                egui::ViewportBuilder::default().with_title("Campfire — окно проверки фокуса")
                    .with_inner_size([420.0,180.0]).with_active(true),
                |viewport_ui,_class| {
                    egui::CentralPanel::default().show(viewport_ui,|interface| {
                        interface.heading("Проверка фонового чата");
                        interface.label("Три синтетических сообщения должны остаться непрочитанными, пока это окно активно. Затем вернитесь в основной чат.");
                    });
                    viewport_ui.ctx().request_repaint_after(Duration::from_millis(50));
                });
        }
        interface
            .ctx()
            .request_repaint_after(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "Explicit isolated unread/focus GUI; synthetic messages, no room or microphone"]
fn unread_messages_ui_fixture() -> anyhow::Result<()> {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::DataPaths::initialize()?;
    let profile_path = paths.settings.join("settings.json");
    let mut loaded = load_settings(&paths.settings)?;
    loaded.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    loaded.value.close_to_tray = false;
    loaded.value.friends.clear();
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let submitted = Arc::new(AtomicBool::new(false));
    let observed = submitted.clone();
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_title("Campfire — непрочитанные")
            .with_inner_size([1040.0, 760.0]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation_context| {
            let mut app = Campfire::new(creation_context, paths, loaded, preferences);
            let room_id = "8".repeat(64);
            let own = iroh::SecretKey::from_bytes(&[1; 32]).public().to_string();
            let friend = iroh::SecretKey::from_bytes(&[2; 32]).public().to_string();
            app.friends_page = false;
            app.room.id = Some(room_id.clone());
            app.room.own_id = own.clone();
            app.room.name = "Проверка непрочитанных".into();
            app.settings.rooms = vec![SavedRoom {
                id: room_id.clone(),
                name: app.room.name.clone(),
                invite: String::new(),
            }];
            app.settings.read_markers = Default::default();
            app.chat.history_room = Some(room_id.clone());
            app.chat.history_own_id = own.clone();
            app.chat.messages = (0..200)
                .map(|index| fixture_message(index, &friend))
                .collect();
            app.settings
                .read_markers
                .reconcile(&room_id, &app.chat.messages[..150], &own);
            for message in &app.chat.messages[150..] {
                app.settings.read_markers.receive(&room_id, message, &own);
            }
            app.chat.message_scroll_target =
                Some(crate::chat::MessageKey::from(&app.chat.messages[150]));
            assert_eq!(app.settings.read_markers.count(&room_id), 50);
            Ok(Box::new(UnreadFixture {
                app,
                phase: Phase::ScrollToBottom,
                background_frames: 0,
                submitted: observed,
                started: Instant::now(),
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Native unread fixture: {error}"))?;
    anyhow::ensure!(
        submitted.load(Ordering::SeqCst),
        "Scroll to bottom, wait for background messages, then return focus"
    );
    let restored = load_settings(profile_path.parent().unwrap())?;
    anyhow::ensure!(
        restored.value.read_markers.count(&"8".repeat(64)) == 0,
        "Read marker was not saved"
    );
    Ok(())
}
