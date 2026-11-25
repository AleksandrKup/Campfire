use super::LayoutFixture;
use crate::{
    app::{RoomEntry, calls::IncomingCall},
    call_states::{CallOutcome, CallPhase, CallSignal, CallTarget},
    chat::{
        MessageKey,
        direct_messages::{Delivery, Entry, compose_message},
    },
    networking::contacts::DirectEvent,
};
use anyhow::{Context, Result};
use eframe::egui;
use std::time::{Duration, Instant};

const SCENARIOS: [&str; 22] = [
    "Входящий звонок",
    "Исходящие звонки",
    "Выбор участников звонка",
    "Личная переписка",
    "Заявка в друзья",
    "Удаление друга",
    "Блокировка друга",
    "Редактирование сообщения",
    "Удаление сообщения",
    "Поиск в комнате",
    "Поиск во всех комнатах",
    "Закреплённые сообщения",
    "Отправка файлов",
    "Запрос на вход",
    "Пропущенные звонки",
    "Карточка профиля",
    "Приглашение",
    "Вложения",
    "Создание комнаты",
    "Вход по приглашению",
    "Ошибка редактирования",
    "Ошибка удаления",
];

impl LayoutFixture {
    pub(super) fn advance_audit_dialog(&mut self) {
        if let Err(error) = self.prepare_dialog(self.next_dialog) {
            self.app.status = format!("Сценарий: {error:#}");
        }
        self.next_dialog = (self.next_dialog + 1) % SCENARIOS.len();
    }

    pub(super) fn reset_audit_dialogs(&mut self) {
        let app = &mut self.app;
        app.settings_dialog = false;
        app.room_dialog = false;
        app.invite_dialog = false;
        app.close_share_dialog();
        app.call.incoming_call = None;
        app.call.outgoing_calls = Default::default();
        app.call.selection = None;
        app.friend_request = None;
        app.contact_removal = None;
        app.missed_calls_dialog = false;
        app.message_changes.close_dialogs();
        app.direct_chat = Default::default();
        app.chat.history_search.close();
        app.all_history = Default::default();
        app.chat.attachments.reset_room();
        app.chat.pinned_messages_open = false;
        app.file_drop.pending = None;
        app.profile_card = None;
        app.room.admission_requests.clear();
    }

    pub(super) fn audit_dialog_menu(&mut self, interface: &mut egui::Ui) {
        interface.menu_button("Другие окна · F8 закрыть", |interface| {
            for (index, label) in SCENARIOS.iter().enumerate() {
                if interface
                    .button(format!("{} · {label}", index + 1))
                    .clicked()
                {
                    if let Err(error) = self.prepare_dialog(index) {
                        self.app.status = format!("Сценарий: {error:#}");
                    }
                    interface.close();
                }
            }
        });
    }

    fn prepare_dialog(&mut self, scenario: usize) -> Result<()> {
        self.reset_audit_dialogs();
        let app = &mut self.app;
        let room_id = app
            .room
            .id
            .clone()
            .context("Сначала перезапустите сценарий комнаты")?;
        let friend = app
            .settings
            .friends
            .first()
            .cloned()
            .context("Нет тестовых друзей")?;
        let contact = friend.address.id;
        match scenario {
            0 => {
                app.call.incoming_call = Some(IncomingCall {
                    name: friend.name.clone(),
                    voice_channel: Default::default(),
                    invite: None,
                    target: CallTarget::Contact(contact.to_string()),
                    call_id: Some("synthetic-layout-call".into()),
                    expires: Instant::now() + Duration::from_secs(600),
                })
            }
            1 => {
                for (index, phase) in [
                    CallPhase::Preparing,
                    CallPhase::Ringing,
                    CallPhase::Accepted,
                    CallPhase::Declined,
                    CallPhase::Busy,
                    CallPhase::Expired,
                    CallPhase::Cancelled,
                    CallPhase::Unreachable,
                ]
                .into_iter()
                .enumerate()
                {
                    let target = CallTarget::RoomPeer(index.to_string());
                    let call_id = format!("synthetic-call-{index}");
                    let now = Instant::now();
                    let outgoing = &mut app.call.outgoing_calls;
                    outgoing.start(
                        target.clone(),
                        format!("Тестовый участник {index} с очень длинным именем"),
                        call_id.clone(),
                        now,
                        Some(true),
                    );
                    let outcome = match phase {
                        CallPhase::Preparing => continue,
                        CallPhase::Ringing => CallOutcome::Ringing,
                        CallPhase::Accepted => CallOutcome::Accepted,
                        CallPhase::Declined => CallOutcome::Declined,
                        CallPhase::Busy => CallOutcome::Busy,
                        CallPhase::Expired => CallOutcome::Expired,
                        CallPhase::Cancelled => CallOutcome::Cancelled,
                        CallPhase::Unreachable => {
                            outgoing.failed(&target, &call_id);
                            continue;
                        }
                    };
                    outgoing.answer(
                        &target,
                        Some(&CallSignal { call_id, outcome }),
                        false,
                        || now,
                    );
                }
            }
            2 => {
                for member in &mut app.room.members {
                    member.presence.voice = false;
                }
                app.open_call_selection();
            }
            3 => {
                app.open_direct_chat(contact);
                let entries = (0..12)
                    .map(|index| Entry {
                        message: compose_message(&format!(
                            "Личное сообщение {index}. {}",
                            "ДлинноеСловоБезПробелов".repeat(6)
                        ))
                        .unwrap(),
                        delivery: if index % 2 == 0 {
                            Delivery::Received
                        } else {
                            Delivery::Pending
                        },
                    })
                    .collect();
                app.direct_chat.handle(
                    DirectEvent::History {
                        contact,
                        entries: Ok(entries),
                    },
                    &app.settings,
                );
            }
            4 => {
                let state = serde_json::from_value(serde_json::json!("incoming"))?;
                let (identifier, _) =
                    app.settings
                        .friend_requests
                        .record(&room_id, friend.clone(), state);
                app.friend_request = Some(identifier);
            }
            5 | 6 => app.contact_removal = Some((contact.to_string(), scenario == 6)),
            7 | 20 => {
                app.begin_message_edit(room_id, MessageKey::from(&app.chat.messages[0]))?;
                if scenario == 20 {
                    app.message_changes.dialog_error(
                        &"Не удалось сохранить изменение. Проверьте доступ к папке данных. "
                            .repeat(3),
                    );
                }
            }
            8 | 21 => {
                app.begin_message_delete(room_id, MessageKey::from(&app.chat.messages[0]))?;
                if scenario == 21 {
                    app.message_changes.dialog_error(
                        &"Не удалось сохранить удаление. Проверьте доступ к папке данных. "
                            .repeat(3),
                    );
                }
            }
            9 => app.chat.history_search.open(),
            10 => app.open_all_history(),
            11 => {
                app.chat.shared_pins_selected = false;
                for message in &app.chat.messages {
                    app.settings
                        .pinned_messages
                        .set(&room_id, MessageKey::from(message), true)?;
                }
                app.chat.pinned_messages_open = true;
            }
            12 => {
                let paths = (0..8)
                    .map(|index| {
                        app.paths.settings.join(format!(
                            "Очень длинное название тестового файла номер {index}.txt"
                        ))
                    })
                    .collect();
                app.file_drop
                    .select(paths, (&room_id, &app.room.name, Default::default()))
                    .map_err(anyhow::Error::msg)?;
            }
            13 => app
                .room
                .admission_requests
                .push(("synthetic-admission".into(), app.room.members[0].clone())),
            14 => {
                for index in 0..10 {
                    app.settings.missed_calls.record(
                        &CallTarget::Contact(contact.to_string()),
                        Some(&format!("synthetic-missed-{index}")),
                        &friend.name,
                        1_795_220_000 + index,
                        crate::missed_calls::MissedReason::Disconnected,
                    );
                }
                app.missed_calls_dialog = true;
            }
            15 => {
                app.profile_card = Some(crate::ui::profile_card::ProfileCard::new(
                    friend.name.clone(),
                    Some(contact),
                    Some(contact),
                ))
            }
            16 => app.invite_dialog = true,
            17 => app.chat.attachments.open(),
            18 | 19 => {
                app.room_entry = if scenario == 18 {
                    RoomEntry::Create
                } else {
                    RoomEntry::Join
                };
                app.room_dialog = true;
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}
