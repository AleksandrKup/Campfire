use super::{Action, Campfire};
use crate::history::retention::{CleanupEvent, RetentionPeriod};
use crate::localization::tr;
use crate::ui::settings;
use campfire_application::history::{CleanupJob, RetentionSettings};
use eframe::egui;
use std::time::{Duration, Instant};

pub(super) struct HistoryRetentionState {
    settings: Box<dyn RetentionSettings>,
    period: RetentionPeriod,
    candidate: Option<RetentionPeriod>,
    load_error: Option<String>,
    job: Option<Box<dyn CleanupJob<Event = CleanupEvent>>>,
    next_run: Option<Instant>,
    retry_rooms: Option<Vec<String>>,
    last_result: Option<String>,
    completed_prunes: Vec<(String, u64)>,
}

impl HistoryRetentionState {
    pub(super) fn load(settings: Box<dyn RetentionSettings>) -> Self {
        let (period, load_error) = match settings.load_period() {
            Ok(period) => (period, None),
            Err(error) => (RetentionPeriod::default(), Some(error.to_string())),
        };
        Self {
            settings,
            period,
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
            .map(|error| tr!(automatic_history_deletion_is_unavailable, error = error))
    }
    pub(super) fn apply(&mut self, period: RetentionPeriod) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.load_error.is_none(),
            tr!(could_not_read_the_history_setting_the_existing_file)
        );
        self.stop();
        if let Err(error) = self.settings.save_period(period) {
            self.period = RetentionPeriod::default();
            self.candidate = None;
            self.retry_rooms = None;
            self.next_run = None;
            let message = tr!(
                cleanup_stopped_until_campfire_closes_saving_failed_so_the,
                error = error
            );
            self.last_result = Some(message.clone());
            anyhow::bail!("{message}");
        }
        self.period = period;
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
        let outcome = self.history_retention.apply(period);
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
            .unwrap_or_else(|| {
                self.history_storage
                    .build_timeline(room_id)
                    .map_err(anyhow::Error::from_boxed)
            });
        match history {
            Ok(startup) => {
                self.chat.timeline.index = Some(startup.index);
                for record in startup.recent.into_iter().flatten() {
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
            }
            Err(error) => {
                eprintln!("history: {error:#}");
                self.status = tr!(could_not_read_message_history).into();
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
            && self.history_retention.period != RetentionPeriod::Forever
        {
            let rooms = self.history_retention.retry_rooms.take();
            match self
                .history_storage
                .clean_history(self.history_retention.period, rooms)
            {
                Ok(job) => self.history_retention.job = Some(job),
                Err(error) => self.status = tr!(could_not_start_history_cleanup, error = error),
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
                    let message = tr!(
                        messages_deleted_rooms_updated_unrecognized_entries_kept_errors,
                        summary.removed_messages,
                        summary.updated_files,
                        summary.preserved_unknown_lines,
                        summary.failed_files
                    );
                    if summary.removed_messages > 0 || summary.failed_files > 0 {
                        self.status = message.clone();
                    }
                    self.history_retention.last_result = Some(if summary.cancelled {
                        tr!(cleanup_stopped, message = message)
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
        settings::section(interface, tr!(local_history_retention), |interface| {
            interface.label(tr!(this_setting_applies_to_messages_and_reactions_in_every));
            if let Some(error) = &self.history_retention.load_error {
                interface.colored_label(
                    crate::ui::theme::danger_color(),
                    tr!(automatic_deletion_is_off_because_the_setting_could_not),
                );
                interface.label(error);
                return;
            }
            let previous = self
                .history_retention
                .candidate
                .unwrap_or(self.history_retention.period);
            let mut chosen = previous;
            egui::ComboBox::from_id_salt("history_retention_period")
                .selected_text(period_label(chosen))
                .show_ui(interface, |interface| {
                    for period in RetentionPeriod::ALL {
                        interface.selectable_value(&mut chosen, period, period_label(period));
                    }
                });
            if previous != chosen {
                if chosen == self.history_retention.period {
                    self.history_retention.candidate = None;
                } else if chosen == RetentionPeriod::Forever {
                    self.actions.push(Action::SetHistoryRetention(chosen));
                } else {
                    self.history_retention.candidate = Some(chosen);
                }
            }
            if let Some(period) = self.history_retention.candidate {
                interface.colored_label(
                    crate::ui::theme::danger_color(),
                    tr!(
                        pending_messages_and_reactions_older_than_will_be_permanently,
                        period_label(period)
                    ),
                );
                interface.horizontal(|interface| {
                    if interface.button(tr!(enable_and_clean_up_history)).clicked() {
                        self.actions.push(Action::SetHistoryRetention(period));
                    }
                    if interface.button(tr!(cancel)).clicked() {
                        self.history_retention.candidate = None;
                    }
                });
            } else if self.history_retention.period != RetentionPeriod::Forever {
                interface.label(tr!(checks_at_startup_and_daily_while_campfire_is_running));
                if self.history_retention.job.is_some() {
                    interface.horizontal(|interface| {
                        interface.spinner();
                        interface.label(tr!(cleaning_up_history_in_the_background));
                    });
                } else if interface.button(tr!(clean_up_now)).clicked() {
                    self.actions.push(Action::RunHistoryCleanup);
                }
            }
            if self.history_retention.retry_rooms.is_some() {
                interface.small(tr!(active_rooms_will_be_checked_again_in_a_few));
            }
            if let Some(result) = &self.history_retention.last_result {
                interface.label(result);
            }
        });
    }
}

#[cfg(test)]
mod tests;

fn period_label(period: RetentionPeriod) -> &'static str {
    match period {
        RetentionPeriod::Forever => tr!(keep_forever),
        RetentionPeriod::SevenDays => tr!(message_7_days),
        RetentionPeriod::ThirtyDays => tr!(message_30_days),
        RetentionPeriod::NinetyDays => tr!(message_90_days),
        RetentionPeriod::OneYear => tr!(message_1_year),
    }
}
