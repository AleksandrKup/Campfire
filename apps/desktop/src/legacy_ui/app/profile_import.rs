use super::Campfire;
use crate::localization::tr;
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
                Err(anyhow::anyhow!(tr!(backup_verification_interrupted)))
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
        settings::section(interface, tr!(restore_profile), |interface| {
            interface.label(tr!(
                the_backup_restores_settings_friends_rooms_and_keys_existing
            ));
            if self.profile_import.worker.is_some() {
                interface.spinner();
                interface.label(tr!(verifying_the_password_and_backup_contents));
                return;
            }
            if let Some(prepared) = &self.profile_import.prepared {
                interface.label(tr!(
                    profile_2,
                    if prepared.name.is_empty() {
                        tr!(unnamed)
                    } else {
                        &prepared.name
                    }
                ));
                interface.label(tr!(public_member_key));
                interface.add(egui::Label::new(&prepared.room_identity).wrap());
                interface.label(tr!(public_contact_key));
                interface.add(egui::Label::new(&prepared.contacts_identity).wrap());
                interface.colored_label(
                    theme::accent_color(),
                    tr!(the_current_profile_will_be_replaced_the_next_time),
                );
                if interface
                    .button(tr!(restore_profile_and_close_campfire))
                    .clicked()
                {
                    let result =
                        crate::profile_settings::save(&self.paths.settings, &self.settings)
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
                if interface.button(tr!(cancel_restore)).clicked() {
                    self.profile_import.clear();
                }
            } else {
                if interface.button(tr!(choose_an_encrypted_backup)).clicked() {
                    self.profile_import.clear();
                    self.profile_import.path = rfd::FileDialog::new()
                        .set_title(tr!(campfire_backup))
                        .set_directory(self.paths.root.join("Backups"))
                        .add_filter(tr!(campfire_backup_2), &["age"])
                        .pick_file();
                }
                if let Some(path) = &self.profile_import.path {
                    interface.label(path.file_name().unwrap_or_default().to_string_lossy());
                    interface.label(tr!(backup_password));
                    crate::ui::profile_backup::password_field(
                        interface,
                        &mut self.profile_import.password,
                        tr!(enter_the_backup_password),
                    );
                    if interface
                        .add_enabled(
                            !self.profile_import.password.is_empty(),
                            egui::Button::new(tr!(verify_backup)),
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
        });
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
                self.profile_import.error = Some(tr!(could_not_start_verification, error = error))
            }
        }
    }
}
