use super::Campfire;
use crate::localization::tr;
use crate::{
    networking::room::Command,
    profile_avatar::{AvatarDigest, ProfileAvatar},
    ui::{avatar::AvatarTexture, settings as settings_ui, theme::danger_color},
};
use eframe::egui;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, mpsc},
    time::{Duration, Instant},
};

mod friends;
pub(super) use friends::FriendAvatars;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaking_images_and_initials_stay_inside_rows_without_moving_neighbors() {
        for scale in [1.0, 1.25, 2.0] {
            for size in [21.0, 32.0] {
                let context = egui::Context::default();
                context.set_pixels_per_point(scale);
                crate::ui::theme::apply_theme(&context);
                let mut cache = AvatarCache::default();
                cache.set_local(
                    "image",
                    Some(ProfileAvatar::solid_for_test([40, 80, 120, 255])),
                );
                let mut silent_rows = Vec::new();
                for speaking in [false, true] {
                    let mut rows = Vec::new();
                    let mut labels = Vec::new();
                    let mut header = egui::Rect::NOTHING;
                    let mut output = context.run_ui(egui::RawInput::default(), |interface| {
                        interface.set_width(220.0);
                        header =
                            crate::ui::controls::navigation_row(interface, "Общий (2)", None, true)
                                .rect;
                        for id in ["image", "initial"] {
                            let row = interface.horizontal(|interface| {
                                cache.show(interface, "Участник", id, size, speaking);
                                labels.push(interface.label("Участник").rect);
                            });
                            rows.push(row.response.rect);
                        }
                    });
                    if speaking {
                        assert_eq!(rows, silent_rows, "Speaking must not shift the layout");
                        let rings = output
                            .shapes
                            .iter()
                            .filter_map(|shape| {
                                if let egui::Shape::Circle(circle) = &shape.shape
                                    && circle.stroke.color == crate::ui::theme::success_color()
                                {
                                    Some(egui::Rect::from_center_size(
                                        circle.center,
                                        egui::Vec2::splat(
                                            2.0 * circle.radius + circle.stroke.width,
                                        ),
                                    ))
                                } else {
                                    None
                                }
                            })
                            .collect::<Vec<_>>();
                        assert_eq!(rings.len(), 2);
                        for (index, ring) in rings.iter().enumerate() {
                            assert!(rows[index].contains_rect(*ring));
                            assert!(!ring.intersects(header));
                            assert!(!ring.intersects(labels[index]));
                            assert!(!ring.intersects(rows[1 - index]));
                        }
                    } else {
                        silent_rows = rows;
                    }
                    output.textures_delta.clear();
                }
            }
        }
    }

    #[test]
    fn duplicate_avatar_requests_and_late_images_do_not_override_current_membership() {
        let mut cache = AvatarCache::default();
        let former = ProfileAvatar::solid_for_test([20, 40, 80, 255]);
        let current = ProfileAvatar::solid_for_test([80, 40, 20, 255]);
        let id = "same-authenticated-key";
        let mut requested = Vec::new();
        let mut enqueue = |digest| {
            requested.push(digest);
            true
        };
        cache.observe(id, Some(former.digest()), &mut enqueue);
        cache.observe(id, Some(former.digest()), &mut enqueue);
        cache.observe(id, Some(current.digest()), &mut enqueue);
        cache.receive(id, former.clone());
        assert!(cache.entries()[id].image.is_none());
        cache.receive(id, current.clone());
        assert_eq!(cache.entries()[id].image.as_ref(), Some(&current));
        cache.observe(id, Some(current.digest()), &mut enqueue);
        cache.observe(id, None, &mut enqueue);
        cache.receive(id, current.clone());
        assert!(!cache.entries().contains_key(id));
        assert_eq!(requested, [former.digest(), current.digest()]);
    }

    #[test]
    fn room_chat_uses_a_saved_friend_avatar_after_the_author_leaves() {
        let room_identity = iroh::SecretKey::generate().public();
        let contact_identity = iroh::SecretKey::generate().public();
        let author = room_identity.to_string();
        let message = serde_json::from_value(serde_json::json!({
            "id": "saved-message", "author": author, "name": "Friend", "text": "Hello", "timestamp": 0,
        })).unwrap();
        let friends = [crate::networking::contacts::Friend {
            name: "Friend".into(),
            address: iroh::EndpointAddr::new(contact_identity),
            room_peer: author.clone(),
            token: String::new(),
        }];
        let context = egui::Context::default();
        let mut room = super::super::rooms::RoomSession::new();
        let mut friend_avatars = AvatarCache::default();
        friend_avatars.set_local(
            &contact_identity.to_string(),
            Some(ProfileAvatar::solid_for_test([20, 40, 80, 255])),
        );
        let render = |room: &super::super::rooms::RoomSession,
                      friends: &[crate::networking::contacts::Friend]| {
            let mut output = context.run_ui(egui::RawInput::default(), |interface| {
                show_chat_avatar(interface, &message, room, friends, &friend_avatars);
            });
            output.textures_delta.clear();
            context.tessellate(output.shapes, output.pixels_per_point).iter().find_map(|primitive| {
                match &primitive.primitive {
                    egui::epaint::Primitive::Mesh(mesh)
                        if matches!(mesh.texture_id, egui::TextureId::Managed(id) if id > 0) =>
                    {
                        Some(mesh.texture_id)
                    }
                    _ => None,
                }
            })
        };
        assert!(render(&room, &[]).is_none());
        let saved = render(&room, &friends).expect("offline friend avatar");
        room.avatars.set_local(
            &author,
            Some(ProfileAvatar::solid_for_test([80, 40, 20, 255])),
        );
        assert_ne!(render(&room, &friends).unwrap(), saved);
        room.avatars.remove(&author);
        assert_eq!(render(&room, &friends), Some(saved));
        room.members.push(crate::networking::room::Member {
            name: "Friend".into(),
            address: iroh::EndpointAddr::new(room_identity),
            presence: Default::default(),
            structured_calls: true,
            contact: None,
        });
        assert!(
            render(&room, &friends).is_none(),
            "An explicit removal takes precedence over the saved avatar"
        );
    }
}

#[derive(Default)]
pub(super) struct AvatarEditor {
    selected_image: Option<mpsc::Receiver<anyhow::Result<Option<ProfileAvatar>>>>,
    texture: AvatarTexture,
    error: Option<String>,
}

struct CachedAvatar {
    digest: AvatarDigest,
    retry_at: Instant,
    image: Option<ProfileAvatar>,
    texture: AvatarTexture,
}

#[derive(Clone, Default)]
pub(super) struct AvatarCache(Arc<Mutex<HashMap<String, CachedAvatar>>>);

impl AvatarCache {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, CachedAvatar>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn image(&self, id: &str) -> Option<ProfileAvatar> {
        self.entries().get(id)?.image.clone()
    }

    fn has_image(&self, id: &str) -> bool {
        self.entries()
            .get(id)
            .is_some_and(|entry| entry.image.is_some())
    }

    pub(super) fn observe(
        &mut self,
        id: &str,
        digest: Option<AvatarDigest>,
        request: impl FnOnce(AvatarDigest) -> bool,
    ) {
        self.observe_digest(id, digest, false, request);
    }

    fn observe_digest(
        &mut self,
        id: &str,
        digest: Option<AvatarDigest>,
        keep_previous: bool,
        request: impl FnOnce(AvatarDigest) -> bool,
    ) {
        let Some(digest) = digest else {
            self.remove(id);
            return;
        };
        let now = Instant::now();
        let mut entries = self.entries();
        let avatar = entries.entry(id.into()).or_insert_with(|| CachedAvatar {
            digest,
            retry_at: now,
            image: None,
            texture: Default::default(),
        });
        if avatar.digest != digest {
            avatar.digest = digest;
            avatar.retry_at = now;
            if !keep_previous {
                avatar.image = None;
                avatar.texture = Default::default();
            }
        }
        if avatar
            .image
            .as_ref()
            .is_none_or(|image| image.digest() != digest)
            && avatar.retry_at <= now
            && request(digest)
        {
            avatar.retry_at = now + Duration::from_secs(10);
        }
    }

    pub(super) fn receive(&mut self, id: &str, avatar: ProfileAvatar) -> bool {
        if let Some(cached) = self.entries().get_mut(id)
            && cached.digest == avatar.digest()
            && cached
                .image
                .as_ref()
                .is_none_or(|image| image.digest() != cached.digest)
        {
            cached.image = Some(avatar);
            cached.texture = Default::default();
            true
        } else {
            false
        }
    }

    fn set_local(&mut self, id: &str, avatar: Option<ProfileAvatar>) {
        if let Some(avatar) = avatar {
            self.entries().insert(
                id.into(),
                CachedAvatar {
                    digest: avatar.digest(),
                    retry_at: Instant::now(),
                    image: Some(avatar),
                    texture: Default::default(),
                },
            );
        } else {
            self.remove(id);
        }
    }

    pub(super) fn remove(&mut self, id: &str) -> bool {
        self.entries().remove(id).is_some()
    }

    pub(super) fn show(
        &self,
        interface: &mut egui::Ui,
        name: &str,
        id: &str,
        size: f32,
        speaking: bool,
    ) {
        let (rectangle, _) = crate::ui::controls::allocate_avatar(interface, size);
        self.paint_at(interface.painter(), rectangle, name, id, speaking);
    }

    pub(super) fn paint_at(
        &self,
        painter: &egui::Painter,
        rectangle: egui::Rect,
        name: &str,
        id: &str,
        speaking: bool,
    ) {
        if let Some(avatar) = self.entries().get_mut(id) {
            avatar.texture.paint_at(
                painter,
                rectangle,
                avatar.image.as_ref(),
                name,
                id,
                speaking,
            );
        } else {
            crate::ui::controls::avatar_at(
                painter,
                rectangle.center(),
                name,
                id,
                rectangle.width(),
                speaking,
            );
        }
    }
}

pub(super) fn show_chat_avatar(
    interface: &mut egui::Ui,
    message: &crate::networking::room::ChatMessage,
    room: &super::rooms::RoomSession,
    friends: &[crate::networking::contacts::Friend],
    friend_images: &AvatarCache,
) {
    if !room.avatars.has_image(&message.author)
        && let Some(contact_id) = friends
            .iter()
            .find(|friend| friend.room_peer == message.author)
            .map(|friend| friend.address.id.to_string())
        && let Ok(author) = message.author.parse::<iroh::EndpointId>()
        && !room
            .members
            .iter()
            .any(|member| member.address.id == author && member.presence.avatar_digest.is_none())
        && friend_images.has_image(&contact_id)
    {
        friend_images.show(interface, &message.name, &contact_id, 36.0, false);
    } else {
        room.avatars
            .show(interface, &message.name, &message.author, 36.0, false);
    }
}

impl Campfire {
    pub(super) fn publish_room_avatar(&mut self) {
        let Some(handle) = &self.room.handle else {
            return;
        };
        if self.room.id.is_none() {
            return;
        }
        let avatar = self.settings.avatar.as_ref();
        let digest = avatar.map(ProfileAvatar::digest);
        if self.room.published_avatar != digest
            && handle
                .commands
                .try_send(Command::SetAvatar(avatar.cloned()))
                .is_ok()
        {
            self.room.published_avatar = digest;
            self.room
                .avatars
                .set_local(&self.room.own_id, avatar.cloned());
        }
    }

    pub(super) fn fetch_room_avatars(&mut self) {
        let Some(handle) = &self.room.handle else {
            return;
        };
        for member in &self.room.members {
            let id = member.address.id.to_string();
            if id == self.room.own_id {
                continue;
            }
            self.room
                .avatars
                .observe(&id, member.presence.avatar_digest, |digest| {
                    handle
                        .commands
                        .try_send(Command::FetchAvatar {
                            peer: id.clone(),
                            digest,
                        })
                        .is_ok()
                });
        }
    }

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
                    .images
                    .show(interface, name, &contact.to_string(), 42.0, false);
            } else {
                self.room.avatars.show(interface, name, key, 42.0, false);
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
        settings_ui::section(interface, tr!(avatar), |interface| {
            interface.horizontal(|interface| {
                self.draw_own_avatar(interface, 52.0, false);
                let selecting = self.avatar_editor.selected_image.is_some();
                interface.vertical(|interface| {
                    if interface
                        .add_enabled(!selecting, egui::Button::new(tr!(choose_image)))
                        .clicked()
                    {
                        self.select_avatar();
                    }
                    if self.settings.avatar.is_some()
                        && interface
                            .add_enabled(!selecting, egui::Button::new(tr!(remove_avatar)))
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
        let title = tr!(choose_a_campfire_avatar);
        let image_filter = tr!(png_and_jpeg_images);
        match std::thread::Builder::new()
            .name("profile-avatar-picker".into())
            .spawn(move || {
                let image = rfd::FileDialog::new()
                    .set_title(title)
                    .add_filter(image_filter, &["png", "jpg", "jpeg"])
                    .pick_file()
                    .as_deref()
                    .map(ProfileAvatar::import)
                    .transpose();
                let _ = sender.send(image);
                context.request_repaint();
            }) {
            Ok(_) => self.avatar_editor.selected_image = Some(receiver),
            Err(_) => self.avatar_editor.error = Some(tr!(could_not_open_the_image_picker).into()),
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
                self.avatar_editor.error = Some(tr!(could_not_finish_picking_an_image).into());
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
        let previous_dismissed = self.settings.steam_avatar_dismissed;
        self.settings.steam_avatar_dismissed = self.settings.avatar.is_none();
        let settings_path = self.paths.settings.join("settings.json");
        if crate::storage::save_json(&settings_path, &self.settings).is_err() {
            // The primary file may already have committed before the backup failed.
            let saved = std::fs::read(&settings_path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<super::Settings>(&bytes).ok())
                .is_some_and(|settings| {
                    settings.avatar == self.settings.avatar
                        && settings.steam_avatar_dismissed == self.settings.steam_avatar_dismissed
                });
            if !saved {
                self.settings.avatar = previous;
                self.settings.steam_avatar_dismissed = previous_dismissed;
                self.avatar_editor.error = Some(tr!(could_not_save_avatar).into());
                return;
            }
            self.avatar_editor.error =
                Some(tr!(avatar_saved_the_settings_backup_is_unavailable).into());
        }
        self.contact_profile_dirty = true;
    }
}
