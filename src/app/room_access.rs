use super::{Action, Campfire};
use crate::networking::room::{Invite, Member};
use eframe::egui;

pub(super) fn revoke_button(interface: &mut egui::Ui, member: &Member, creator: bool) -> bool {
    if !creator {
        return false;
    }
    let clicked = interface
        .button("Отозвать вход в комнату")
        .on_hover_text(format!("Ключ: {}", member.address.id))
        .clicked();
    if clicked {
        interface.close();
    }
    clicked
}
impl Campfire {
    pub(super) fn is_room_creator(&self) -> bool {
        Invite::parse(&self.room.invite_output)
            .is_ok_and(|invite| invite.host.id.to_string() == self.room.own_id)
    }
    pub(super) fn draw_room_access_controls(&mut self, interface: &mut egui::Ui) {
        let creator = self.is_room_creator();
        let revoked: Vec<_> = self
            .room
            .access_decisions
            .iter()
            .filter(|decision| decision.revoked)
            .cloned()
            .collect();
        if !creator && revoked.is_empty() {
            return;
        }
        interface.collapsing("Доступ к комнате", |interface| {
            interface.label("Устройства получат изменения после восстановления связи.");
            if creator {
                interface.label("Отозвать доступ по ключу участника");
                interface.add(
                    egui::TextEdit::singleline(&mut self.room.access_key_input)
                        .char_limit(64)
                        .hint_text("Публичный ключ из карточки участника"),
                );
                let member = self
                    .room
                    .access_key_input
                    .trim()
                    .parse::<iroh::PublicKey>()
                    .ok()
                    .filter(|member| member.to_string() != self.room.own_id);
                if interface
                    .add_enabled(
                        member.is_some(),
                        egui::Button::new("Отозвать вход для ключа"),
                    )
                    .clicked()
                {
                    self.actions.push(Action::SetMemberAccess {
                        member: member.unwrap(),
                        revoked: true,
                    });
                    self.room.access_key_input.clear();
                }
            }
            if revoked.is_empty() {
                interface.weak("Отозванных ключей нет");
            }
            egui::ScrollArea::vertical()
                .id_salt("revoked_room_members")
                .max_height(220.0)
                .show(interface, |interface| {
                    for decision in revoked {
                        interface.push_id(decision.member, |interface| {
                            interface.strong(&decision.name);
                            interface.add(
                                egui::Label::new(
                                    egui::RichText::new(decision.member.to_string()).monospace(),
                                )
                                .wrap(),
                            );
                            if creator && interface.button("Восстановить вход для ключа").clicked()
                            {
                                self.actions.push(Action::SetMemberAccess {
                                    member: decision.member,
                                    revoked: false,
                                });
                            }
                            interface.separator();
                        });
                    }
                });
        });
    }
}
