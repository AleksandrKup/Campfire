use super::{Action, Campfire};
use crate::ui::{profile_backup::BackupForm, settings, theme};
use age::secrecy::SecretString;
use eframe::egui;
use std::{path::PathBuf, sync::mpsc};
use zeroize::Zeroizing;

#[derive(Default)]
pub(super) struct ProfileBackup {
    pub(super) form: BackupForm,
    worker: Option<mpsc::Receiver<anyhow::Result<PathBuf>>>,
    result: Option<Result<PathBuf, String>>,
}

impl ProfileBackup {
    fn poll(&mut self) {
        let Some(worker) = &self.worker else { return };
        self.result = match worker.try_recv() {
            Ok(result) => Some(result.map_err(|error| format!("{error:#}"))),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Экспорт прерван".into())),
        };
        self.worker = None;
    }
}

impl Campfire {
    pub(super) fn draw_profile_backup(&mut self, interface: &mut egui::Ui) {
        self.profile_backup.poll();
        settings::section(
            interface,
            "Резервная копия профиля",
            |interface| {
                interface.label("Настройки и ключи сохраняются в DataCampfire/Backups. Переписки и файлы в копию не входят.");
                if let Some(password) = self
                    .profile_backup
                    .form
                    .show(interface, self.profile_backup.worker.is_some())
                {
                    self.start_profile_backup(interface.ctx(), password);
                }
                if self.profile_backup.worker.is_some() {
                    interface.horizontal(|interface| {
                        interface.spinner();
                        interface.label("Шифруем профиль…");
                    });
                }
                match &self.profile_backup.result {
                    Some(Ok(path)) => {
                        interface
                            .colored_label(theme::success_color(), "Зашифрованная копия сохранена");
                        if interface.button("Показать в папке").clicked() {
                            self.actions.push(Action::Reveal(path.clone()));
                        }
                    }
                    Some(Err(error)) => {
                        interface.colored_label(theme::danger_color(), error);
                    }
                    None => {}
                }
            },
        );
    }

    fn start_profile_backup(&mut self, context: &egui::Context, password: SecretString) {
        let snapshot = match serde_json::to_string(&self.settings) {
            Ok(snapshot) => Zeroizing::new(snapshot),
            Err(_) => {
                self.profile_backup.result = Some(Err("Не удалось подготовить настройки".into()));
                return;
            }
        };
        let paths = self.paths.clone();
        let repaint = context.clone();
        let (sender, receiver) = mpsc::channel();
        self.profile_backup.result = None;
        match std::thread::Builder::new()
            .name("campfire-profile-backup".into())
            .spawn(move || {
                let _ = sender.send(crate::profile_backup::export(&paths, &snapshot, password));
                repaint.request_repaint();
            }) {
            Ok(_) => self.profile_backup.worker = Some(receiver),
            Err(error) => {
                self.profile_backup.result =
                    Some(Err(format!("Не удалось запустить экспорт: {error}")))
            }
        }
    }
}
