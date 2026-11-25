use super::super::{Campfire, load_settings};
use crate::{
    chat::{
        ChatMessage,
        revisions::{MessageChange, MessageOperation},
    },
    networking::room::{self, Command, Event, RoomHandle},
};
use eframe::egui;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const ORIGINAL: &str = "Сообщение для редактирования";
const EDITED: &str = "Исправленный текст";
const PEER_EDITED: &str = "Правка друга получена";

fn wait_event(handle: &RoomHandle, predicate: impl Fn(&Event) -> bool) -> anyhow::Result<Event> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let event = handle
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
        if predicate(&event) {
            return Ok(event);
        }
    }
}

struct Fixture {
    app: Campfire,
    peer: Option<RoomHandle>,
    remote_copy: ChatMessage,
    peer_message: ChatMessage,
    own_edit_delivered: bool,
    peer_edit_sent: bool,
    peer_edit_saved: bool,
    deletion_dialog_seen: bool,
    deletion_cancelled: bool,
    started: Instant,
    completed: Arc<AtomicBool>,
}

impl Fixture {
    fn verify(&mut self, context: &egui::Context) {
        if self.completed.load(Ordering::Relaxed) {
            return;
        }
        assert!(
            self.started.elapsed() < Duration::from_secs(240),
            "Message change fixture timed out"
        );
        let peer = self.peer.as_ref().unwrap();
        while let Ok(event) = peer.events.try_recv() {
            if let Event::MessageChanged { author, change } = event
                && author == self.remote_copy.author
            {
                change.apply_to(&author, &mut self.remote_copy).unwrap();
                self.own_edit_delivered |= self.remote_copy.text == EDITED;
            }
        }
        if self.own_edit_delivered && !self.peer_edit_sent {
            let change = MessageChange::new(
                &self.peer_message,
                &self.peer_message.author,
                MessageOperation::Edit {
                    text: PEER_EDITED.into(),
                },
            )
            .unwrap();
            peer.commands
                .blocking_send(Command::ChangeMessage(change))
                .unwrap();
            self.peer_edit_sent = true;
        }
        self.peer_edit_saved |= self.app.chat.messages.iter().any(|message| {
            message.id == self.peer_message.id
                && message.author == self.peer_message.author
                && message.text == PEER_EDITED
        });
        if self.app.message_changes.deleting.is_some() {
            self.deletion_dialog_seen = true;
        } else if self.deletion_dialog_seen && !self.remote_copy.is_deleted() {
            self.deletion_cancelled = true;
        }
        if self.remote_copy.is_deleted() {
            assert!(self.own_edit_delivered && self.peer_edit_saved && self.deletion_cancelled);
            let room_id = self.app.room.id.as_ref().unwrap();
            let mut records = Vec::new();
            self.app
                .history_storage
                .visit(room_id, &mut |record| records.push(record))
                .unwrap();
            let own = records
                .iter()
                .find(|record| {
                    record.message.id == self.remote_copy.id
                        && record.message.author == self.remote_copy.author
                })
                .unwrap();
            assert!(own.message.is_deleted());
            assert!(
                self.app
                    .chat
                    .messages
                    .iter()
                    .any(|message| message.id == self.remote_copy.id
                        && message.author == self.remote_copy.author
                        && message.is_deleted())
            );
            assert!(
                records
                    .iter()
                    .any(|record| record.message.text == PEER_EDITED)
            );
            let bytes =
                std::fs::read_to_string(self.app.paths.chats.join(format!("{room_id}.jsonl")))
                    .unwrap();
            assert!(!bytes.contains(ORIGINAL) && !bytes.contains(EDITED));
            println!(
                "GUI edit, incoming peer edit, cancellation and deletion persisted; peer received both own changes"
            );
            self.completed.store(true, Ordering::Relaxed);
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for Fixture {
    fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(context, frame);
        self.verify(context);
    }
    fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(interface, frame);
    }
    fn on_exit(&mut self, graphics_context: Option<&eframe::glow::Context>) {
        let host = self.app.room.handle.take();
        let peer = self.peer.take();
        let handles = [
            host.as_ref().map(|handle| handle.fixture_runtime()),
            peer.as_ref(),
        ];
        for handle in handles.into_iter().flatten() {
            let _ = handle.commands.blocking_send(Command::Stop);
        }
        for handle in handles.into_iter().flatten() {
            handle.stop_and_wait().unwrap();
        }
        drop(host);
        drop(peer);
        self.app.on_exit(graphics_context);
    }
}

#[test]
#[ignore = "Explicit two-node loopback GUI edit/delete fixture; no microphone or screen capture"]
fn message_changes_ui_fixture() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::initialize()?;
    let mut loaded = load_settings(&paths.settings)?;
    loaded.value.name = "Проверка правок".into();
    loaded.value.friends.clear();
    loaded.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    loaded.value.show_members = true;
    loaded.value.close_to_tray = false;
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let host = room::start_automatically_approved_fixture(
        paths.settings.clone(),
        "Проверка правок".into(),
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
        channel: crate::chat::channels::TextChannel::General,
        text: ORIGINAL.into(),
        media: None,
        reply_to: None,
    })?;
    let Event::Message(remote_copy) = wait_event(
        &peer,
        |event| matches!(event, Event::Message(message) if message.text == ORIGINAL),
    )?
    else {
        unreachable!()
    };
    peer.commands.blocking_send(Command::Text {
        channel: crate::chat::channels::TextChannel::General,
        text: "Сообщение друга".into(),
        media: None,
        reply_to: None,
    })?;
    let Event::Message(peer_message) = wait_event(
        &peer,
        |event| matches!(event, Event::Message(message) if message.text == "Сообщение друга"),
    )?
    else {
        unreachable!()
    };
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_title("Campfire — проверка правок")
            .with_inner_size([1280.0, 820.0]),
        event_loop_builder: Some(Box::new(crate::configure_test_event_loop)),
        ..Default::default()
    };
    let completed = Arc::new(AtomicBool::new(false));
    let completed_after_run = completed.clone();
    eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, loaded, preferences);
            let room_id = invite.room_id();
            app.room.id = Some(room_id.clone());
            app.room.own_id = own_id;
            app.room.name = "Проверка правок".into();
            app.room.invite_output = invite.encode().expect("Valid fixture invitation");
            app.remember_invitation(&invite).unwrap();
            app.room.handle = Some(host.into());
            app.friends_page = false;
            app.voice_page = false;
            app.load_room_history(&room_id);
            Ok(Box::new(Fixture {
                app,
                peer: Some(peer),
                remote_copy,
                peer_message,
                own_edit_delivered: false,
                peer_edit_sent: false,
                peer_edit_saved: false,
                deletion_dialog_seen: false,
                deletion_cancelled: false,
                started: Instant::now(),
                completed,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Native fixture: {error}"))?;
    anyhow::ensure!(
        completed_after_run.load(Ordering::Relaxed),
        "Окно закрыто до завершения сценария правок и удаления"
    );
    Ok(())
}
