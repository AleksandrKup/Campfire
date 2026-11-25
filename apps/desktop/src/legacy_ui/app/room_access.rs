use super::{Action, Campfire};
use crate::localization::tr;
use crate::networking::room::{Invite, Member};
use eframe::egui;

pub(super) fn revoke_button(interface: &mut egui::Ui, member: &Member, creator: bool) -> bool {
    if !creator {
        return false;
    }
    let clicked = interface
        .button(tr!(revoke_room_access))
        .on_hover_text(tr!(key_2, member.address.id))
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
        interface.collapsing(tr!(room_access), |interface| {
            interface.label(tr!(devices_receive_changes_when_they_reconnect));
            if creator {
                interface.label(tr!(revoke_access_by_member_key));
                interface.add(
                    egui::TextEdit::singleline(&mut self.room.access_key_input)
                        .char_limit(64)
                        .hint_text(tr!(public_key_from_the_member_s_profile)),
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
                        egui::Button::new(tr!(revoke_access_for_key)),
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
                interface.weak(tr!(no_revoked_keys));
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
                            if creator && interface.button(tr!(restore_access_for_key)).clicked() {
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
