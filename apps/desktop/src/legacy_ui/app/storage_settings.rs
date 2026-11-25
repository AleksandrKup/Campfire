use super::Campfire;
use crate::localization::tr;
use crate::{
    storage_usage::{Event, Job, LocalCopy, Usage},
    ui::file_transfer::format_bytes,
};
use eframe::egui;

#[derive(Default)]
pub(super) struct StorageState {
    job: Option<Job>,
    usage: Option<Box<Usage>>,
    confirmation: Option<LocalCopy>,
    search: String,
    result: Option<String>,
}

impl StorageState {
    pub(super) fn dismiss_confirmation(&mut self) {
        self.confirmation = None;
    }
}

impl Campfire {
    fn refresh_storage_usage(&mut self) {
        match Job::scan(self.paths.root.clone()) {
            Ok(job) => self.storage_state.job = Some(job),
            Err(error) => {
                self.storage_state.result = Some(tr!(
                    could_not_start_calculating_storage_usage,
                    error = error
                ))
            }
        }
    }

    pub(super) fn poll_storage_usage(&mut self) {
        let Some(event) = self.storage_state.job.as_ref().and_then(Job::poll) else {
            return;
        };
        self.storage_state.job = None;
        match event {
            Event::Scanned(usage) => self.storage_state.usage = Some(usage),
            Event::Removed {
                attachment_id,
                path,
                bytes,
            } => {
                self.chat.forget_local_copy(&attachment_id, &path);
                self.storage_state.result = Some(tr!(local_copy_deleted, format_bytes(bytes)));
                self.refresh_storage_usage();
            }
            Event::Failed(error) => self.storage_state.result = Some(error),
        }
    }

    pub(super) fn draw_storage_settings(&mut self, interface: &mut egui::Ui) {
        let busy = self.storage_state.job.is_some();
        interface.label(tr!(campfire_data_stored_next_to_the_executable));
        if interface
            .add_enabled(
                !busy && self.storage_state.confirmation.is_none(),
                egui::Button::new(tr!(refresh_storage_usage)),
            )
            .clicked()
        {
            self.storage_state.result = None;
            self.refresh_storage_usage();
        }
        if busy {
            interface.horizontal(|interface| {
                interface.spinner();
                interface.label(tr!(working_with_the_data_folder));
            });
        }
        if let Some(result) = &self.storage_state.result {
            interface.label(result);
        }
        if let Some(copy) = &self.storage_state.confirmation {
            interface.separator();
            interface.strong(if copy.is_partial() {
                tr!(delete_partial_copy)
            } else {
                tr!(delete_downloaded_copy)
            });
            interface.label(format!("{} · {}", copy.label(), format_bytes(copy.size())));
            interface.label(if copy.is_partial() {
                tr!(deletion_is_permanent_downloading_again_starts_from_scratch_and)
            } else {
                tr!(deletion_is_permanent_the_message_remains_in_history_downloading)
            });
            let mut confirm = false;
            let mut cancel = false;
            interface.horizontal(|interface| {
                cancel = interface.button(tr!(cancel)).clicked();
                confirm = interface
                    .add(egui::Button::new(
                        egui::RichText::new(tr!(delete_local_copy))
                            .color(crate::ui::theme::danger_color()),
                    ))
                    .clicked();
            });
            if cancel {
                self.storage_state.confirmation = None;
            } else if confirm {
                let copy = self
                    .storage_state
                    .confirmation
                    .take()
                    .expect("Deletion confirmation exists");
                match Job::remove(self.paths.root.clone(), copy) {
                    Ok(job) => self.storage_state.job = Some(job),
                    Err(error) => {
                        self.storage_state.result =
                            Some(tr!(could_not_start_deletion, error = error))
                    }
                }
            }
            return;
        }
        let Some(usage) = &self.storage_state.usage else {
            return;
        };
        interface.separator();
        for (name, category) in [
            tr!(chats),
            tr!(files),
            tr!(settings_and_application_data),
            tr!(other),
        ]
        .into_iter()
        .zip(usage.categories.iter())
        {
            interface.label(tr!(
                files_2,
                format_bytes(category.bytes),
                category.files,
                name = name
            ));
        }
        interface.small(tr!(shown_sizes_are_logical_file_sizes_disk_usage_can));
        if usage.incomplete || usage.skipped > 0 {
            interface.colored_label(
                crate::ui::theme::accent_color(),
                tr!(
                    the_scan_reached_a_limit_or_encountered_inaccessible_paths,
                    usage.skipped
                ),
            );
        }
        interface.separator();
        interface.strong(tr!(local_attachment_copies_largest_first));
        interface.small(tr!(
            you_can_delete_selected_downloaded_or_partial_copies_storage
        ));
        interface.add(
            egui::TextEdit::singleline(&mut self.storage_state.search)
                .hint_text(tr!(find_a_file_by_name_or_id)),
        );
        let search = self.storage_state.search.to_lowercase();
        let mut selected = None;
        let mut shown = 0;
        egui::ScrollArea::vertical()
            .id_salt("storage_downloads")
            .max_height(220.0)
            .show(interface, |interface| {
                for copy in usage
                    .copies
                    .iter()
                    .filter(|copy| {
                        copy.label().to_lowercase().contains(&search)
                            || copy.attachment_id.to_lowercase().contains(&search)
                    })
                    .take(50)
                {
                    shown += 1;
                    interface.push_id((&copy.attachment_id, &copy.name), |interface| {
                        interface.horizontal_wrapped(|interface| {
                            let name: String = copy.label().chars().take(64).collect();
                            interface.label(name).on_hover_text(&copy.name);
                            interface.small(format_bytes(copy.size()));
                            if interface
                                .add_enabled(!busy, egui::Button::new(tr!(delete)))
                                .clicked()
                            {
                                selected = Some(copy.clone());
                            }
                        });
                    });
                }
            });
        if shown == 0 {
            interface.label(tr!(no_matching_downloads_refresh_after_downloading_a_file));
        }
        interface.small(tr!(showing_up_to_50_matches_narrow_the_search_to));
        self.storage_state.confirmation = selected;
    }
}

#[cfg(test)]
mod tests;
