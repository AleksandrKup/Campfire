use super::*;
use crate::{
    app::{Campfire, load_settings},
    storage::DataPaths,
    ui::window_preferences::WindowPreferences,
};
use anyhow::{Context, Result, ensure};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use winit::platform::windows::EventLoopBuilderExtWindows;

const OLD_IMAGE_ID: &str = "archived-image";

struct Fixture {
    app: Campfire,
    jumping: bool,
    opening_frames: u8,
    old: MessageKey,
    started: Instant,
    outcome: Arc<Mutex<Option<Result<()>>>>,
}

impl Fixture {
    fn advance(&mut self) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(20),
            "The virtual chat did not finish the jump"
        );
        if !self.jumping {
            let distance = self.app.chat.timeline.painted_distance_from_bottom;
            ensure!(
                distance <= 1.0,
                "An opening chat frame was painted {distance:.1} points from the bottom"
            );
            ensure!(
                self.app
                    .chat
                    .messages
                    .iter()
                    .any(|message| message.id == "239"),
                "The latest message should already be cached when opening the chat"
            );
            self.opening_frames += 1;
            if self.opening_frames < 4 {
                return Ok(false);
            }
            self.app.chat.message_scroll_target = Some(self.old.clone());
            self.jumping = true;
            return Ok(false);
        }
        if self.app.chat.message_scroll_target.is_some() {
            return Ok(false);
        }
        ensure!(
            self.app.chat.channel == TextChannel::Games,
            "Jump did not switch to the message's channel"
        );
        ensure!(
            self.app
                .chat
                .messages
                .iter()
                .any(|message| self.old.matches(message)),
            "The old message was not loaded"
        );
        ensure!(
            !self
                .app
                .chat
                .messages
                .iter()
                .any(|message| message.id == "239"),
            "Messages from the previous viewport were kept in memory"
        );
        println!("Virtual chat jumped to an uncached message with an image attachment");
        Ok(true)
    }
}

impl eframe::App for Fixture {
    fn ui(&mut self, interface: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.app.draw_chat(interface);
        if interface.ctx().will_discard() {
            return;
        }
        match self.advance() {
            Ok(false) => interface
                .ctx()
                .request_repaint_after(Duration::from_millis(15)),
            result => {
                *self.outcome.lock().unwrap() = Some(result.map(|_| ()));
                interface
                    .ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

#[test]
#[ignore = "Native isolated window checks virtual chat and a disk-backed cross-channel jump"]
fn virtual_chat_jumps_to_an_uncached_message_in_the_native_window() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = DataPaths::initialize()?;
    let mut settings = load_settings(&paths.settings)?;
    settings.value.close_to_tray = false;
    settings.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    settings.value.rooms.clear();
    settings.value.friends.clear();
    let preferences = WindowPreferences::load(&paths.settings)?;
    let room = iroh::SecretKey::generate().public().to_string();
    let storage = HistoryStorage::new(paths.chats.clone());
    let author = iroh::SecretKey::generate().public().to_string();
    for number in 0..240 {
        let mut message: ChatMessage = serde_json::from_value(serde_json::json!({
            "author":author, "name":"Тест", "id":number.to_string(),
            "text":"Проверка журнала", "timestamp":number,
        }))?;
        if number < 100 {
            message.channel = TextChannel::Games;
        }
        if number == 11 {
            let attachment = crate::networking::files::Attachment {
                id: OLD_IMAGE_ID.to_owned(),
                name: "archived-image.png".to_owned(),
                size: 1024,
                sha256: "0".repeat(64),
            };
            ensure!(
                crate::networking::files::existing_download(&paths.files, &attachment).is_none(),
                "Expected the attachment to have no local copy"
            );
            message.attachments.push(attachment);
        }
        storage.append(&room, &message, number)?;
    }
    let outcome = Arc::new(Mutex::new(None));
    let report = outcome.clone();
    eframe::run_native(
        "Campfire — проверка ленты чата",
        eframe::NativeOptions {
            persist_window: false,
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([800.0, 600.0])
                .with_active(false),
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, settings, preferences);
            app.room.id = Some(room.clone());
            app.room.name = "Проверка ленты".into();
            app.room.own_id = iroh::SecretKey::generate().public().to_string();
            app.friends_page = false;
            app.load_room_history(&room);
            Ok(Box::new(Fixture {
                app,
                jumping: false,
                opening_frames: 0,
                old: MessageKey::from_parts(&author, "11"),
                started: Instant::now(),
                outcome: report,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Native virtual chat: {error}"))?;
    outcome
        .lock()
        .unwrap()
        .take()
        .context("The virtual chat fixture closed early")?
}
