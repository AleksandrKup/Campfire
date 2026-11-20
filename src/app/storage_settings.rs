use super::Campfire;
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
                self.storage_state.result = Some(format!("Не удалось начать подсчёт: {error:#}"))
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
                bytes,
            } => {
                self.chat.downloaded.remove(&attachment_id);
                self.chat.downloads.remove(&attachment_id);
                self.chat.file_verifications.remove(&attachment_id);
                self.chat.attachments.reset_room();
                self.storage_state.result =
                    Some(format!("Локальная копия удалена: {}", format_bytes(bytes)));
                self.refresh_storage_usage();
            }
            Event::Failed(error) => self.storage_state.result = Some(error),
        }
    }

    pub(super) fn draw_storage_settings(&mut self, interface: &mut egui::Ui) {
        let busy = self.storage_state.job.is_some();
        interface.label("Объём собственных данных Campfire рядом с EXE.");
        if interface
            .add_enabled(
                !busy && self.storage_state.confirmation.is_none(),
                egui::Button::new("Обновить объём данных"),
            )
            .clicked()
        {
            self.storage_state.result = None;
            self.refresh_storage_usage();
        }
        if busy {
            interface.horizontal(|interface| {
                interface.spinner();
                interface.label("Работа с папкой данных…");
            });
        }
        if let Some(result) = &self.storage_state.result {
            interface.label(result);
        }
        if let Some(copy) = &self.storage_state.confirmation {
            interface.separator();
            interface.strong(if copy.is_partial() {
                "Удалить частичную копию?"
            } else {
                "Удалить скачанную копию?"
            });
            interface.label(format!("{} · {}", copy.label(), format_bytes(copy.size())));
            interface.label(if copy.is_partial() {
                "Удаление окончательное. Следующая попытка начнёт скачивание с нуля. Нужен доступный отправитель со своей копией."
            } else {
                "Удаление окончательное. Сообщение останется в истории. Для повторного скачивания понадобится доступный отправитель со своей копией."
            });
            let mut confirm = false;
            let mut cancel = false;
            interface.horizontal(|interface| {
                cancel = interface.button("Отмена").clicked();
                confirm = interface
                    .add(egui::Button::new(
                        egui::RichText::new("Удалить локальную копию").color(crate::ui::theme::RED),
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
                            Some(format!("Не удалось начать удаление: {error:#}"))
                    }
                }
            }
            return;
        }
        let Some(usage) = &self.storage_state.usage else {
            return;
        };
        interface.separator();
        for (name, category) in ["Чаты", "Файлы", "Настройки и служебные данные", "Прочее"]
            .into_iter()
            .zip(usage.categories.iter())
        {
            interface.label(format!(
                "{name}: {} · файлов {}",
                format_bytes(category.bytes),
                category.files
            ));
        }
        interface.small("Указаны логические размеры файлов; размер на диске может отличаться. Подсчёт ограничен 100 000 записей и 5 000 локальных копий.");
        if usage.incomplete || usage.skipped > 0 {
            interface.colored_label(crate::ui::theme::ACCENT, format!("Снимок неполный: достигнут предел или есть недоступные пути/ссылки. Пропущено: {}", usage.skipped));
        }
        interface.separator();
        interface.strong("Локальные копии вложений — сначала крупные");
        interface.small("Можно удалить выбранную скачанную или частичную копию. Чаты и исходящие снимки учитываются в объёме.");
        interface.add(
            egui::TextEdit::singleline(&mut self.storage_state.search)
                .hint_text("Найти файл по имени или ID"),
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
                                .add_enabled(!busy, egui::Button::new("Удалить…"))
                                .clicked()
                            {
                                selected = Some(copy.clone());
                            }
                        });
                    });
                }
            });
        if shown == 0 {
            interface.label(
                "Подходящих скачанных копий нет. Можно обновить снимок после загрузки файла.",
            );
        }
        interface.small("Показано до 50 подходящих файлов. Для остальных уточни поиск.");
        self.storage_state.confirmation = selected;
    }
}

#[cfg(test)]
mod tests;
