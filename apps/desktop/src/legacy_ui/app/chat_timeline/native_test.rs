use super::*;
use crate::history::HistoryStorage;
use crate::{
    app::{Campfire, load_settings},
    ui::window_preferences::WindowPreferences,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use winit::platform::windows::EventLoopBuilderExtWindows;

const OLD_IMAGE_ID: &str = "archived-image";

struct Fixture {
    app: Campfire,
    jumping: bool,
    old: MessageKey,
    started: Instant,
    outcome: Arc<Mutex<Option<Result<()>>>>,
}

impl Fixture {
    fn advance(&mut self) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(20),
            "The virtual chat did not finish the jump and load the embedded thumbnail"
        );
        if !self.jumping {
            ensure!(
                self.app
                    .chat
                    .messages
                    .iter()
                    .any(|message| message.id == "239"),
                "The latest message should already be cached when opening the chat"
            );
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
        if !self.app.chat.attachments.has_preview_texture(OLD_IMAGE_ID) {
            return Ok(false);
        }
        println!(
            "Virtual chat jumped to an old message and loaded its embedded thumbnail without a local copy"
        );
        Ok(true)
    }
}

impl eframe::App for Fixture {
    fn ui(&mut self, interface: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.app.draw_chat(interface);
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
    let paths = crate::storage::initialize()?;
    let mut settings = load_settings(&paths.settings)?;
    settings.value.close_to_tray = false;
    settings.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    settings.value.rooms.clear();
    settings.value.friends.clear();
    let preferences = WindowPreferences::load(&paths.settings)?;
    let room = iroh::SecretKey::generate().public().to_string();
    let storage = HistoryStorage::new(paths.chats.clone());
    let author = iroh::SecretKey::generate().public().to_string();
    let thumbnail = crate::media::image_preview::encode_thumbnail(image::RgbaImage::from_pixel(
        160,
        90,
        image::Rgba([255, 160, 80, 255]),
    ))
    .context("Could not generate the fixture thumbnail")?;
    for number in 0..240 {
        let mut message: ChatMessage = serde_json::from_value(serde_json::json!({
            "author":author, "name":"Тест", "id":number.to_string(),
            "text":"Проверка журнала", "timestamp":number,
        }))?;
        if number < 100 {
            message.channel = TextChannel::Games;
        }
        if number == 11 {
            let attachment = crate::chat::attachments::Attachment {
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
            message
                .image_previews
                .insert(OLD_IMAGE_ID.to_owned(), STANDARD.encode(&thumbnail));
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
