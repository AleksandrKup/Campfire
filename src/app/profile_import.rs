use super::Campfire;
use crate::{
    profile_import::PreparedProfile,
    ui::{settings, theme},
};
use age::secrecy::SecretString;
use eframe::egui;
use std::{path::PathBuf, sync::mpsc};
use zeroize::{Zeroize, Zeroizing};

#[derive(Default)]
pub(super) struct ProfileImport {
    path: Option<PathBuf>,
    password: Zeroizing<String>,
    worker: Option<mpsc::Receiver<anyhow::Result<PreparedProfile>>>,
    prepared: Option<PreparedProfile>,
    error: Option<String>,
}

impl ProfileImport {
    pub(super) fn clear(&mut self) {
        self.password.zeroize();
        self.prepared = None;
        self.worker = None;
        self.error = None;
    }

    fn poll(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("Проверка копии прервана"))
            }
        };
        self.worker = None;
        match result {
            Ok(profile) => self.prepared = Some(profile),
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }
}

impl Campfire {
    pub(super) fn draw_profile_import(&mut self, interface: &mut egui::Ui) {
        self.profile_import.poll();
        settings::section(
            interface,
            "Восстановление профиля",
            |interface| {
                interface.label("Восстанавливаются настройки, друзья, комнаты и ключи. Переписки и файлы в копию не входят и сохранятся на этом ПК.");
                if self.profile_import.worker.is_some() {
                    interface.spinner();
                    interface.label("Проверяем пароль и содержимое копии…");
                    return;
                }
                if let Some(prepared) = &self.profile_import.prepared {
                    interface.label(format!(
                        "Профиль: {}",
                        if prepared.name.is_empty() {
                            "Без имени"
                        } else {
                            &prepared.name
                        }
                    ));
                    interface.label("Публичный ключ участника:");
                    interface.add(egui::Label::new(&prepared.room_identity).wrap());
                    interface.label("Публичный ключ контакта:");
                    interface.add(egui::Label::new(&prepared.contacts_identity).wrap());
                    interface.colored_label(theme::accent_color(), "Текущий профиль будет заменён при следующем запуске. Его настройки и ключи останутся в DataCampfire/Settings/Recovery. Campfire сейчас закроется.");
                    if interface
                        .button("Восстановить профиль и закрыть Campfire")
                        .clicked()
                    {
                        let result = crate::storage::save_json(
                            &self.paths.settings.join("settings.json"),
                            &self.settings,
                        )
                        .and_then(|()| {
                            crate::profile_import::schedule(&self.paths.settings, prepared)
                        });
                        match result {
                            Ok(_) => {
                                self.exiting = true;
                                interface
                                    .ctx()
                                    .send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            Err(error) => self.profile_import.error = Some(format!("{error:#}")),
                        }
                    }
                    if interface.button("Отмена восстановления").clicked() {
                        self.profile_import.clear();
                    }
                } else {
                    if interface.button("Выбрать зашифрованную копию…").clicked()
                    {
                        self.profile_import.clear();
                        self.profile_import.path = rfd::FileDialog::new()
                            .set_title("Резервная копия Campfire")
                            .set_directory(self.paths.root.join("Backups"))
                            .add_filter("Копия Campfire", &["age"])
                            .pick_file();
                    }
                    if let Some(path) = &self.profile_import.path {
                        interface.label(path.file_name().unwrap_or_default().to_string_lossy());
                        interface.label("Пароль копии");
                        crate::ui::profile_backup::password_field(
                            interface,
                            &mut self.profile_import.password,
                            "Введите пароль копии",
                        );
                        if interface
                            .add_enabled(
                                !self.profile_import.password.is_empty(),
                                egui::Button::new("Проверить копию"),
                            )
                            .clicked()
                        {
                            self.inspect_profile_copy(interface.ctx());
                        }
                    }
                }
                if let Some(error) = &self.profile_import.error {
                    interface.colored_label(theme::danger_color(), error);
                }
            },
        );
    }

    fn inspect_profile_copy(&mut self, context: &egui::Context) {
        let Some(path) = self.profile_import.path.clone() else {
            return;
        };
        let password = SecretString::from(std::mem::take(&mut *self.profile_import.password));
        let repaint = context.clone();
        let (sender, receiver) = mpsc::channel();
        self.profile_import.error = None;
        match std::thread::Builder::new()
            .name("campfire-profile-import".into())
            .spawn(move || {
                let _ = sender.send(crate::profile_import::inspect(&path, password));
                repaint.request_repaint();
            }) {
            Ok(_) => self.profile_import.worker = Some(receiver),
            Err(error) => {
                self.profile_import.error = Some(format!("Не удалось запустить проверку: {error}"))
            }
        }
    }
}
