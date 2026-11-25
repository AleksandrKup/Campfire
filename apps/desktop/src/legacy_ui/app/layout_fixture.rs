//! Synthetic full-window layout inspection, without capture or real friends.
use super::{Campfire, SavedRoom, load_settings};
use crate::chat::ChatMessage;
use crate::networking::room::{self, Member, Presence};
use crate::ui::settings::SettingsPage;
use anyhow::{Context, Result};
use eframe::{App, egui};
use std::{sync::Arc, time::Duration};
use winit::platform::windows::EventLoopBuilderExtWindows;

mod dialogs;

struct LayoutFixture {
    app: Campfire,
    next_dialog: usize,
}
impl App for LayoutFixture {
    fn logic(&mut self, context: &egui::Context, _: &mut eframe::Frame) {
        self.app.poll_storage_usage();
        context.request_repaint_after(Duration::from_millis(100));
    }
    fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
        if interface.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F8)) {
            self.reset_audit_dialogs();
        }
        if interface.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F9)) {
            self.advance_audit_dialog();
        }
        egui::Panel::top("layout_fixture_controls").show(interface, |interface| {
            interface.horizontal_wrapped(|interface| {
                interface.strong("Проверка вёрстки");
                if interface.button("Комната").clicked() {
                    self.app.settings_dialog = false;
                    self.app.friends_page = false;
                    self.app.update_call_presentation(
                        super::call_presentation::Message::ExitFullscreen,
                    );
                }
                if interface.button("Друзья").clicked() {
                    self.app.settings_dialog = false;
                    self.app.friends_page = true;
                }
                for (label, page) in [
                    ("Профиль", SettingsPage::Profile),
                    ("Приложение", SettingsPage::Application),
                    ("Голос", SettingsPage::Voice),
                    ("Хранилище", SettingsPage::Storage),
                ] {
                    if interface.button(label).clicked() {
                        self.app.settings_page = page;
                        self.app.settings_dialog = true;
                    }
                }
                for (label, size) in [("1000×650", [1000.0, 650.0]), ("1380×900", [1380.0, 900.0])]
                {
                    if interface.button(label).clicked() {
                        interface
                            .ctx()
                            .send_viewport_cmd(egui::ViewportCommand::InnerSize(size.into()));
                    }
                }
                for percent in [100, 125] {
                    if interface.button(format!("{percent}%")).clicked() {
                        let scale = serde_json::from_str(&percent.to_string()).unwrap();
                        self.app.set_interface_scale(interface.ctx(), scale);
                    }
                }
                if interface.button("Демонстрация").clicked() {
                    self.app.settings_dialog = false;
                    self.app.share_dialog = true;
                    self.app.sources = vec![(
                        "Тестовый источник с очень длинным названием окна приложения".into(),
                        crate::media::screen::Source::Display(Some("synthetic-layout".into())),
                    )];
                    self.app.selected_source = 0;
                    self.app.settings.share_audio = true;
                    self.app.share_preview = Some(super::share_preview::SharePreview::Ready(
                        interface.ctx().load_texture(
                            "synthetic-layout-preview",
                            egui::ColorImage::filled([640, 360], egui::Color32::DARK_BLUE),
                            egui::TextureOptions::LINEAR,
                        ),
                    ));
                }
                if interface.button("Меню трея").clicked()
                    && let Some(desktop) = &self.app.desktop
                {
                    desktop.show_fixture_menu();
                }
                if interface.button("Главная").clicked() {
                    self.app.room.handle.take();
                    self.app.room.id = None;
                    self.app.room.members.clear();
                    self.app.call.in_voice = false;
                    self.app.friends_page = false;
                    self.app.settings.show_members = false;
                }
                self.audit_dialog_menu(interface);
            });
        });
        self.app.ui(interface, frame);
    }
    fn on_exit(&mut self, graphics: Option<&eframe::glow::Context>) {
        self.app.on_exit(graphics);
    }
}

#[test]
#[ignore = "Explicit full-window synthetic layout review; no microphone, screen capture or external peers"]
fn responsive_interface_layout_ui_fixture() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::initialize()?;
    let mut loaded = load_settings(&paths.settings)?;
    loaded.value.close_to_tray = false;
    loaded.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    loaded.value.name = "Очень длинное имя участника Campfire".into();
    loaded.value.rooms.clear();
    loaded.value.friends.clear();
    loaded.value.game_overlay.enabled = false;
    loaded.value.global_shortcuts = Default::default();
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_title("Campfire — проверка вёрстки")
            .with_inner_size([1000.0, 650.0])
            .with_min_inner_size([800.0, 500.0]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native("Campfire — проверка вёрстки", options, Box::new(move |creation| {
        let history = crate::history::HistoryStorage::new(paths.chats.clone());
        let mut services = crate::bootstrap::desktop_services(&paths, creation);
        services.history = Arc::new(history.clone());
        let mut app = Campfire::with_services(creation, paths, loaded, preferences, services);
        let handle = room::start_shared(
            app.paths.settings.clone(), app.settings.name.clone(), None, app.active_network_mode,
            None, app.contacts.fixture_endpoint(),
            app.history_storage.clone(),
        );
        let (invitation, own_id) = loop {
            let event = handle.events.recv_timeout(Duration::from_secs(10)).context("Synthetic room did not start")?;
            if let room::Event::Ready { invite, own_id } = event { break (invite, own_id); }
        };
        app.room.id = Some(invitation.room_id());
        app.room.name = "Очень длинное название комнаты для проверки выравнивания панелей".into();
        app.settings.rooms.push(SavedRoom { id: invitation.room_id(), name: app.room.name.clone(), invite: String::new() });
        app.room.own_id = own_id;
        app.room.handle = Some(handle.into());
        app.room.invite_output = invitation.encode()?;
        app.chat.history_room = app.room.id.clone();
        app.chat.history_own_id.clone_from(&app.room.own_id);
        app.room.members = (1u8..=10).map(|index| Member {
            structured_calls: true,
            name: format!("Участник {index} с очень длинным именем"),
            address: iroh::EndpointAddr::new(iroh::SecretKey::from_bytes(&[index; 32]).public()),
            presence: Presence { voice: true, voice_channel: Some(crate::voice_channels::VoiceChannel::General), voice_epoch: u64::from(index), sharing: index <= 3, speaking: index <= 4, ..Default::default() },
            contact: None,
        }).collect();
        for member in app.room.members.iter().take(2) {
            let id = member.address.id.to_string();
            let avatar = crate::profile_avatar::ProfileAvatar::solid_for_test([92, 120, 164, 255]);
            app.room.avatars.observe(&id, Some(avatar.digest()), |_| true);
            app.room.avatars.receive(&id, avatar);
        }
        app.chat.messages = (0..12).map(|index| ChatMessage {
            channel: Default::default(), id: format!("layout-message-{index}"),
            author: app.room.members[index % 10].address.id.to_string(),
            name: app.room.members[index % 10].name.clone(),
            text: format!("Сообщение {index}: проверяем перенос длинного текста, отступы и расположение кнопок. {}", "ОченьДлинноеСловоБезПробелов".repeat(5)),
            timestamp: 1_795_220_000 + index as u64 * 60,
            revision: None, attachment: None, attachments: vec![], image_previews: Default::default(), media: None, reply_to: None,
        }).collect();
        app.chat.messages[0].author.clone_from(&app.room.own_id);
        for message in &app.chat.messages {
            history.append(&invitation.room_id(), message, message.timestamp)?;
        }
        for (index, member) in app.room.members.iter().enumerate() {
            let id = member.address.id.to_string();
            app.settings.friends.push(crate::contacts::Friend { name: member.name.clone(), address: member.address.clone(), room_peer: id.clone(), token: "synthetic-layout-token".into() });
            app.friend_online.insert(id.clone(), index % 3 != 0);
            app.friend_presences.insert(id, crate::profile_presence::ProfilePresence { status: "Очень длинный статус друга, который должен аккуратно обрезаться".into(), ..Default::default() });
        }
        app.call.in_voice = true;
        app.friends_page = false;
        app.settings.show_members = true;
        app.settings.show_call_chat = true;
        app.settings.profile_presence.status = "Проверка очень длинного пользовательского статуса".into();
        Ok(Box::new(LayoutFixture { app, next_dialog: 0 }))
    })).map_err(|error| anyhow::anyhow!("Layout fixture: {error}"))
}
