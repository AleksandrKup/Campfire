use super::{Action, Campfire};
use crate::history::retention::{CleanupEvent, CleanupJob, RetentionPeriod, RetentionPolicy};
use crate::ui::settings;
use eframe::egui;
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub(super) struct HistoryRetentionState {
    policy: RetentionPolicy,
    candidate: Option<RetentionPeriod>,
    load_error: Option<String>,
    job: Option<CleanupJob>,
    next_run: Option<Instant>,
    retry_rooms: Option<Vec<String>>,
    last_result: Option<String>,
    completed_prunes: Vec<(String, u64)>,
}

impl HistoryRetentionState {
    pub(super) fn load(directory: &Path) -> Self {
        let (policy, load_error) = match RetentionPolicy::load(directory) {
            Ok(policy) => (policy, None),
            Err(error) => (RetentionPolicy::default(), Some(error.to_string())),
        };
        Self {
            policy,
            candidate: None,
            load_error,
            job: None,
            next_run: None,
            retry_rooms: None,
            last_result: None,
            completed_prunes: Vec::new(),
        }
    }
    pub(super) fn notice(&self) -> Option<String> {
        self.load_error
            .as_ref()
            .map(|error| format!("Автоудаление истории недоступно: {error}"))
    }
    pub(super) fn apply(
        &mut self,
        directory: &Path,
        period: RetentionPeriod,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.load_error.is_none(),
            "Настройку истории не удалось прочитать; существующий файл не изменён"
        );
        let policy = RetentionPolicy::with_period(period);
        self.stop();
        if let Err(error) = policy.save(directory) {
            self.policy = RetentionPolicy::default();
            self.candidate = None;
            self.retry_rooms = None;
            self.next_run = None;
            let message = format!(
                "Очистка остановлена до закрытия Campfire. Настройка не сохранена; при следующем запуске возможен прежний срок: {error}"
            );
            self.last_result = Some(message.clone());
            anyhow::bail!("{message}");
        }
        self.policy = policy;
        self.candidate = None;
        self.retry_rooms = None;
        self.next_run = None;
        self.last_result = None;
        Ok(())
    }
    pub(super) fn run_now(&mut self) {
        if self.job.is_none() {
            self.next_run = None;
            self.retry_rooms = None;
        }
    }
    pub(super) fn dismiss_confirmation(&mut self) {
        self.candidate = None;
    }
    pub(super) fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            for event in job.stop_and_drain() {
                if let CleanupEvent::Pruned { room_id, cutoff } = event {
                    self.completed_prunes.push((room_id, cutoff));
                }
            }
        }
    }
    fn apply_completed_prunes(
        &mut self,
        chat: &mut super::chat::ChatState,
        search: &mut crate::ui::chat::search::all_rooms::AllRoomsSearch,
    ) {
        for (room_id, cutoff) in std::mem::take(&mut self.completed_prunes) {
            apply_history_prune(chat, search, &room_id, cutoff);
        }
    }
}

fn apply_history_prune(
    chat: &mut super::chat::ChatState,
    search: &mut crate::ui::chat::search::all_rooms::AllRoomsSearch,
    room_id: &str,
    cutoff: u64,
) {
    search.invalidate();
    if chat.history_room.as_deref() == Some(room_id) {
        chat.discard_old_history(cutoff);
    }
}

impl Campfire {
    pub(super) fn set_history_retention(&mut self, period: RetentionPeriod) -> anyhow::Result<()> {
        let outcome = self.history_retention.apply(&self.paths.settings, period);
        // A worker may have committed since the last UI poll. Apply its queued
        // effects even if saving the replacement policy failed.
        self.history_retention
            .apply_completed_prunes(&mut self.chat, &mut self.all_history);
        outcome
    }
    pub(super) fn load_room_history(&mut self, room_id: &str) {
        self.chat.history_room = Some(room_id.into());
        self.chat.history_own_id.clone_from(&self.room.own_id);
        let history = self
            .room
            .handle
            .as_ref()
            .and_then(|handle| handle.take_initial_history(room_id))
            .unwrap_or_else(|| self.history_storage.load(room_id));
        match history {
            Ok(records) => {
                for record in records {
                    let received_at = record.received_at();
                    let message = record.message;
                    if !self
                        .chat
                        .seen
                        .insert(crate::chat::MessageKey::from(&message))
                    {
                        continue;
                    }
                    self.chat
                        .received_at
                        .insert(crate::chat::MessageKey::from(&message), received_at);
                    for attachment in message
                        .files()
                        .filter(|_| message.author != self.room.own_id)
                    {
                        if let Some(path) = crate::networking::files::existing_download(
                            &self.paths.files,
                            attachment,
                        ) {
                            self.chat.downloaded.insert(attachment.id.clone(), path);
                        }
                    }
                    self.chat.messages.push(message);
                }
                self.load_room_reactions(room_id);
                let previously_tracked =
                    crate::chat::channels::TextChannel::ALL
                        .iter()
                        .all(|channel| {
                            self.settings
                                .read_markers
                                .contains_room(&channel.scope(room_id))
                        });
                if self.reconcile_room_unread(room_id) {
                    if previously_tracked {
                        self.settings_changed_at.get_or_insert_with(Instant::now);
                    } else {
                        // Persist the migration/empty-room boundary before any
                        // newly queued delivery can be appended to history.
                        self.save_settings();
                    }
                }
                if self.chat.message_scroll_target.is_none()
                    && let Some(key) = self
                        .settings
                        .read_markers
                        .first(&self.chat.channel.scope(room_id))
                {
                    self.chat.message_scroll_target = Some(key.clone());
                }
            }
            Err(error) => {
                eprintln!("history: {error:#}");
                self.status = "Не удалось прочитать историю сообщений".into();
            }
        }
    }
    pub(super) fn poll_history_retention(&mut self) {
        self.history_retention
            .apply_completed_prunes(&mut self.chat, &mut self.all_history);
        let due = self
            .history_retention
            .next_run
            .is_none_or(|next| Instant::now() >= next);
        if self.history_retention.job.is_none()
            && due
            && self.history_retention.load_error.is_none()
            && self.history_retention.policy.period != RetentionPeriod::Forever
        {
            let rooms = self.history_retention.retry_rooms.take();
            match CleanupJob::start(
                self.history_storage.clone(),
                self.history_retention.policy.period,
                rooms,
            ) {
                Ok(job) => self.history_retention.job = Some(job),
                Err(error) => {
                    self.status = format!("Не удалось запустить очистку истории: {error}")
                }
            }
            self.history_retention.next_run = Some(Instant::now() + Duration::from_secs(86_400));
        }
        while let Some(job) = self.history_retention.job.as_ref() {
            let event = job.poll();
            match event {
                Ok(None) => break,
                Ok(Some(CleanupEvent::Pruned { room_id, cutoff })) => {
                    apply_history_prune(&mut self.chat, &mut self.all_history, &room_id, cutoff);
                }
                Ok(Some(CleanupEvent::Finished(summary))) => {
                    self.history_retention.stop();
                    let message = format!(
                        "Удалено сообщений: {}. Комнат обновлено: {}. Нераспознанных записей оставлено: {}. Ошибок: {}.",
                        summary.removed_messages,
                        summary.updated_files,
                        summary.preserved_unknown_lines,
                        summary.failed_files
                    );
                    if summary.removed_messages > 0 || summary.failed_files > 0 {
                        self.status = message.clone();
                    }
                    self.history_retention.last_result = Some(if summary.cancelled {
                        format!("Очистка остановлена. {message}")
                    } else {
                        message
                    });
                    if !summary.busy_rooms.is_empty() {
                        self.history_retention.retry_rooms = Some(summary.busy_rooms);
                        self.history_retention.next_run =
                            Some(Instant::now() + Duration::from_secs(30));
                    }
                    break;
                }
                Ok(Some(CleanupEvent::Failed(error))) => {
                    self.history_retention.stop();
                    self.history_retention.last_result = Some(error.clone());
                    self.status = error;
                    break;
                }
                Err(error) => {
                    self.history_retention.stop();
                    self.history_retention.last_result = Some(error.to_string());
                    self.status = error.to_string();
                    break;
                }
            }
        }
    }

    pub(super) fn draw_history_retention_settings(&mut self, interface: &mut egui::Ui) {
        settings::section(
            interface,
            "Хранение локальной истории",
            |interface| {
                interface.label("Настройка действует на сообщения и реакции во всех комнатах на этом ПК. Вложения и черновики не удаляются. Для новых сообщений и реакций срок считается с получения на этом ПК, для старой истории — по времени сообщения.");
                if let Some(error) = &self.history_retention.load_error {
                    interface.colored_label(
                        crate::ui::theme::danger_color(),
                        "Автоудаление отключено: настройку не удалось прочитать.",
                    );
                    interface.label(error);
                    return;
                }
                let previous = self
                    .history_retention
                    .candidate
                    .unwrap_or(self.history_retention.policy.period);
                let mut chosen = previous;
                egui::ComboBox::from_id_salt("history_retention_period")
                    .selected_text(chosen.label())
                    .show_ui(interface, |interface| {
                        for period in RetentionPeriod::ALL {
                            interface.selectable_value(&mut chosen, period, period.label());
                        }
                    });
                if previous != chosen {
                    if chosen == self.history_retention.policy.period {
                        self.history_retention.candidate = None;
                    } else if chosen == RetentionPeriod::Forever {
                        self.actions.push(Action::SetHistoryRetention(chosen));
                    } else {
                        self.history_retention.candidate = Some(chosen);
                    }
                }
                if let Some(period) = self.history_retention.candidate {
                    interface.colored_label(crate::ui::theme::danger_color(), format!("Не применено. Сообщения и реакции старше выбранного срока ({}) будут безвозвратно удалены из локальной истории. Это не удаляет копии у друзей.", period.label()));
                    interface.horizontal(|interface| {
                        if interface.button("Включить и очистить историю").clicked()
                        {
                            self.actions.push(Action::SetHistoryRetention(period));
                        }
                        if interface.button("Отмена").clicked() {
                            self.history_retention.candidate = None;
                        }
                    });
                } else if self.history_retention.policy.period != RetentionPeriod::Forever {
                    interface.label("Проверка при запуске и раз в сутки, пока Campfire работает.");
                    if self.history_retention.job.is_some() {
                        interface.horizontal(|interface| {
                            interface.spinner();
                            interface.label("Очищаем историю в фоне…");
                        });
                    } else if interface.button("Очистить сейчас").clicked() {
                        self.actions.push(Action::RunHistoryCleanup);
                    }
                }
                if self.history_retention.retry_rooms.is_some() {
                    interface.small("Активные комнаты проверим повторно через несколько секунд.");
                }
                if let Some(result) = &self.history_retention.last_result {
                    interface.label(result);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests;
