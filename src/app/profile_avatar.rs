use super::Campfire;
use crate::{
    networking::contacts::Command,
    profile_avatar::{AvatarDigest, ProfileAvatar},
    ui::{avatar::AvatarTexture, settings as settings_ui, theme::danger_color},
};
use eframe::egui;
use std::{
    collections::HashMap,
    sync::mpsc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::Sender;

#[derive(Default)]
pub(super) struct AvatarEditor {
    selected_image: Option<mpsc::Receiver<anyhow::Result<Option<ProfileAvatar>>>>,
    texture: AvatarTexture,
    error: Option<String>,
}

struct FriendAvatar {
    digest: AvatarDigest,
    retry_at: Instant,
    image: Option<ProfileAvatar>,
    texture: AvatarTexture,
}

#[derive(Default)]
pub(super) struct FriendAvatars(HashMap<String, FriendAvatar>);

impl FriendAvatars {
    pub(super) fn observe(
        &mut self,
        id: &str,
        digest: Option<AvatarDigest>,
        commands: &Sender<Command>,
    ) {
        let Some(digest) = digest else {
            self.remove(id);
            return;
        };
        let now = Instant::now();
        let friend = self.0.entry(id.into()).or_insert_with(|| FriendAvatar {
            digest,
            retry_at: now,
            image: None,
            texture: Default::default(),
        });
        if friend.digest != digest {
            friend.digest = digest;
            friend.retry_at = now;
            friend.image = None;
            friend.texture = Default::default();
        }
        if friend.image.is_none()
            && friend.retry_at <= now
            && commands
                .try_send(Command::FetchAvatar {
                    id: id.into(),
                    digest,
                })
                .is_ok()
        {
            friend.retry_at = now + Duration::from_secs(10);
        }
    }

    pub(super) fn receive(
        &mut self,
        id: &str,
        digest: AvatarDigest,
        avatar: Option<ProfileAvatar>,
    ) {
        if let Some(friend) = self.0.get_mut(id)
            && friend.digest == digest
            && avatar
                .as_ref()
                .is_some_and(|avatar| avatar.digest() == digest)
        {
            friend.image = avatar;
        }
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.0.remove(id);
    }

    pub(super) fn show(&mut self, interface: &mut egui::Ui, name: &str, id: &str) {
        if let Some(friend) = self.0.get_mut(id) {
            friend
                .texture
                .show(interface, friend.image.as_ref(), name, id, 42.0, false);
        } else {
            crate::ui::controls::avatar(interface, name, id, 42.0, false);
        }
    }
}

impl Campfire {
    pub(super) fn show_profile_card(&mut self, context: &egui::Context) -> bool {
        let Some(profile) = &self.profile_card else {
            return false;
        };
        let room_identity = profile.room_identity();
        let contact_identity = profile.contact_identity();
        let own_room = self.room.own_id.parse().ok();
        let own_contact = self.contact_address.as_ref().map(|address| address.id);
        let is_own_profile = room_identity.is_some() && room_identity == own_room
            || contact_identity.is_some() && contact_identity == own_contact
            || room_identity.is_none() && contact_identity.is_none();
        profile.show(context, |interface, name, key| {
            if is_own_profile {
                self.avatar_editor.texture.show(
                    interface,
                    self.settings.avatar.as_ref(),
                    name,
                    key,
                    42.0,
                    false,
                );
            } else if let Some(contact) = contact_identity {
                self.friend_avatars
                    .show(interface, name, &contact.to_string());
            } else {
                crate::ui::controls::avatar(interface, name, key, 42.0, false);
            }
        })
    }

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
