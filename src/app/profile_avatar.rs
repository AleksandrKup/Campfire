use super::Campfire;
use crate::{
    profile_avatar::ProfileAvatar,
    ui::{avatar::AvatarTexture, settings as settings_ui, theme::danger_color},
};
use eframe::egui;
use std::sync::mpsc;

#[derive(Default)]
pub(super) struct AvatarEditor {
    selected_image: Option<mpsc::Receiver<anyhow::Result<Option<ProfileAvatar>>>>,
    texture: AvatarTexture,
    error: Option<String>,
}

impl Campfire {
    pub(super) fn draw_own_avatar(&mut self, interface: &mut egui::Ui, size: f32, speaking: bool) {
        self.avatar_editor.texture.show(
            interface,
            self.settings.avatar.as_ref(),
            &self.settings.name,
            &self.room.own_id,
            size,
            speaking,
        );
    }

    pub(super) fn draw_avatar_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, "Аватар", |interface| {
            interface.horizontal(|interface| {
                self.draw_own_avatar(interface, 52.0, false);
                let selecting = self.avatar_editor.selected_image.is_some();
                interface.vertical(|interface| {
                    if interface
                        .add_enabled(!selecting, egui::Button::new("Выбрать изображение"))
                        .clicked()
                    {
                        self.select_avatar();
                    }
                    if self.settings.avatar.is_some()
                        && interface
                            .add_enabled(!selecting, egui::Button::new("Удалить аватар"))
                            .clicked()
                    {
                        self.save_avatar(None);
                    }
                    if selecting {
                        interface.spinner();
                    }
                });
            });
            if let Some(error) = &self.avatar_editor.error {
                interface.colored_label(danger_color(), error);
            }
        });
    }

    fn select_avatar(&mut self) {
        self.avatar_editor.error = None;
        let (sender, receiver) = mpsc::channel();
        let context = self.context.clone();
        match std::thread::Builder::new()
            .name("profile-avatar-picker".into())
            .spawn(move || {
                let image = rfd::FileDialog::new()
                    .set_title("Выберите аватар Campfire")
                    .add_filter("Изображения PNG и JPEG", &["png", "jpg", "jpeg"])
                    .pick_file()
                    .as_deref()
                    .map(ProfileAvatar::import)
                    .transpose();
                let _ = sender.send(image);
                context.request_repaint();
            }) {
            Ok(_) => self.avatar_editor.selected_image = Some(receiver),
            Err(_) => {
                self.avatar_editor.error = Some("Не удалось открыть выбор изображения".into())
            }
        }
    }

    pub(super) fn poll_avatar_selection(&mut self) {
        let Some(selection) = &self.avatar_editor.selected_image else {
            return;
        };
        match selection.try_recv() {
            Ok(result) => {
                self.avatar_editor.selected_image = None;
                match result {
                    Ok(Some(avatar)) => self.save_avatar(Some(avatar)),
                    Ok(None) => {}
                    Err(error) => self.avatar_editor.error = Some(error.to_string()),
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.avatar_editor.selected_image = None;
                self.avatar_editor.error = Some("Не удалось завершить выбор изображения".into());
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn save_avatar(&mut self, avatar: Option<ProfileAvatar>) {
        self.avatar_editor.error = None;
        if self.settings.avatar == avatar {
            return;
        }
        let previous = std::mem::replace(&mut self.settings.avatar, avatar);
        if crate::storage::save_json(&self.paths.settings.join("settings.json"), &self.settings)
            .is_err()
        {
            self.settings.avatar = previous;
            self.avatar_editor.error = Some("Не удалось сохранить аватар".into());
        } else {
            self.contact_profile_dirty = true;
        }
    }
}
