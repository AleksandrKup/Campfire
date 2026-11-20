use crate::ui::controls;
use crate::ui::theme::{background_color, border_color, muted_text_color, surface_color};
use eframe::egui::{self, Color32, RichText, Stroke};
use iroh::EndpointId;
use sha2::{Digest, Sha256};

pub(crate) struct ProfileCard {
    name: String,
    room_identity: Option<EndpointId>,
    contact_identity: Option<EndpointId>,
}

impl ProfileCard {
    pub(crate) fn new(
        name: String,
        room_identity: Option<EndpointId>,
        contact_identity: Option<EndpointId>,
    ) -> Self {
        Self {
            name,
            room_identity,
            contact_identity,
        }
    }

    pub(crate) fn room_identity(&self) -> Option<EndpointId> {
        self.room_identity
    }

    pub(crate) fn contact_identity(&self) -> Option<EndpointId> {
        self.contact_identity
    }

    pub(crate) fn show(
        &self,
        context: &egui::Context,
        draw_avatar: impl FnOnce(&mut egui::Ui, &str, &str),
    ) -> bool {
        let width = (context.content_rect().width() - 82.0).clamp(270.0, 500.0);
        let modal = egui::Modal::new(egui::Id::new("profile_card"))
            .backdrop_color(Color32::from_black_alpha(148))
            .frame(
                egui::Frame::new()
                    .fill(background_color())
                    .corner_radius(14)
                    .stroke(Stroke::new(1.0, border_color()))
                    .inner_margin(20),
            )
            .show(context, |interface| {
                interface.set_width(width);
                let avatar_key = self
                    .room_identity
                    .or(self.contact_identity)
                    .map(|identity| identity.to_string());
                interface.horizontal(|interface| {
                    draw_avatar(
                        interface,
                        &self.name,
                        avatar_key.as_deref().unwrap_or(&self.name),
                    );
                    interface.label(RichText::new(&self.name).strong().size(22.0));
                });
                interface.add_space(8.0);
                if self.room_identity.is_none() && self.contact_identity.is_none() {
                    interface.label("Отпечаток появится после подключения профиля.");
                } else {
                    interface.label(
                        RichText::new("Сверяйте полный отпечаток ключа с участником.")
                            .color(muted_text_color()),
                    );
                    if let Some(identity) = self.room_identity {
                        show_fingerprint(interface, "Ключ участника комнаты", identity);
                    }
                    if let Some(identity) = self.contact_identity {
                        show_fingerprint(interface, "Ключ контакта", identity);
                    }
                }
                interface.add_space(8.0);
                interface
                    .with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |interface| interface.add(controls::primary_button("Готово")).clicked(),
                    )
                    .inner
            });
        modal.inner || modal.should_close()
    }
}

pub(crate) fn name_button(interface: &mut egui::Ui, name: &str) -> bool {
    interface
        .add(
            egui::Button::new(RichText::new(name).strong())
                .frame(false)
                .truncate(),
        )
        .on_hover_text(format!("{name}\nОткрыть профиль"))
        .clicked()
}

fn fingerprint(identity: EndpointId) -> String {
    format!("{:x}", Sha256::digest(identity.as_bytes()))
}

fn show_fingerprint(interface: &mut egui::Ui, label: &str, identity: EndpointId) {
    let fingerprint = fingerprint(identity);
    let groups = (0..fingerprint.len())
        .step_by(8)
        .map(|start| &fingerprint[start..(start + 8).min(fingerprint.len())])
        .collect::<Vec<_>>()
        .join(" ");
    egui::Frame::new()
        .fill(surface_color())
        .corner_radius(8)
        .inner_margin(10)
        .show(interface, |interface| {
            interface.vertical(|interface| {
                interface.set_min_width(interface.available_width());
                interface.horizontal_wrapped(|interface| {
                    interface.label(RichText::new(label).strong());
                    if interface.small_button("Копировать").clicked() {
                        interface.ctx().copy_text(fingerprint);
                    }
                });
                interface.add(
                    egui::Label::new(RichText::new(groups).monospace())
                        .selectable(true)
                        .wrap(),
                );
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_depends_on_the_key_even_when_display_names_collide() {
        let original_identity = iroh::SecretKey::from_bytes(&[1; 32]).public();
        let new_identity = iroh::SecretKey::from_bytes(&[2; 32]).public();
        let original = ProfileCard::new("Саша".into(), Some(original_identity), None);
        let renamed = ProfileCard::new("Александр".into(), Some(original_identity), None);
        let same_name = ProfileCard::new("Саша".into(), Some(new_identity), None);
        let original_fingerprint = fingerprint(original.room_identity.unwrap());
        assert_eq!(original_fingerprint.len(), 64);
        assert_eq!(
            original_fingerprint,
            fingerprint(renamed.room_identity.unwrap())
        );
        assert_ne!(
            original_fingerprint,
            fingerprint(same_name.room_identity.unwrap())
        );
    }
}
