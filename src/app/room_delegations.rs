use super::{Action, Campfire};
use eframe::egui;
impl Campfire {
    pub(super) fn can_confirm_admission(&self) -> bool {
        self.is_room_creator()
            || (!self.room.private_call
                && self.room.admission_delegations.iter().any(|decision| {
                    decision.member.to_string() == self.room.own_id
                        && decision.may_admit
                        && decision.expires_at > crate::networking::room::timestamp()
                }))
    }
    pub(super) fn draw_admission_delegations(&mut self, interface: &mut egui::Ui) {
        if self.room.private_call {
            return;
        }
        let creator = self.is_room_creator();
        let Some(room_id) = self.room.id.clone() else {
            return;
        };
        let decisions = self.room.admission_delegations.clone();
        if !creator && decisions.is_empty() {
            return;
        }
        interface.collapsing("Организаторы комнаты", |interface| {
            interface.label("Создатель может разрешить другому участнику подтверждать вход. Полномочия действуют 7 дней; остальные настройки комнаты остаются у создателя.");
            if creator {
                interface.add(egui::TextEdit::singleline(&mut self.room.delegation_key_input).char_limit(64)
                    .hint_text("Публичный ключ участника"));
                let member = self.room.delegation_key_input.trim().parse::<iroh::PublicKey>().ok()
                    .filter(|member| member.to_string() != self.room.own_id)
                    .filter(|member| !self.room.access_decisions.iter().any(|decision| decision.member == *member && decision.revoked));
                if interface.add_enabled(member.is_some(), egui::Button::new("Разрешить подтверждать вход на 7 дней")).clicked() {
                    self.actions.push(Action::SetAdmissionDelegation {room_id:room_id.clone(), member:member.unwrap(), may_admit:true});
                    self.room.delegation_key_input.clear();
                }
            }
            egui::ScrollArea::vertical().id_salt("admission_organizers").max_height(220.0).show(interface, |interface| {
                for decision in &decisions {
                    interface.push_id(decision.member, |interface| {
                        interface.strong(&decision.name);
                        let remaining = decision.expires_at.saturating_sub(crate::networking::room::timestamp());
                        interface.weak(if !decision.may_admit {"Полномочия отозваны".to_owned()}
                            else if remaining == 0 {"Срок полномочий истёк".to_owned()}
                            else {format!("Может подтверждать вход · ещё {} ч.", remaining.div_ceil(3600))});
                        interface.add(egui::Label::new(egui::RichText::new(decision.member.to_string()).monospace()).wrap());
                        if creator {
                            interface.horizontal(|interface| {
                                if interface.button("Продлить на 7 дней").clicked() {
                                    self.actions.push(Action::SetAdmissionDelegation {room_id:room_id.clone(), member:decision.member, may_admit:true});
                                }
                                if decision.may_admit && interface.button("Отозвать полномочия").clicked() {
                                    self.actions.push(Action::SetAdmissionDelegation {room_id:room_id.clone(), member:decision.member, may_admit:false});
                                }
                            });
                        }
                        interface.separator();
                    });
                }
            });
        });
    }
}

pub(super) fn member_management_button(
    interface: &mut egui::Ui,
    room: &super::rooms::RoomSession,
    member: &crate::networking::room::Member,
    creator: bool,
) -> Option<Action> {
    if !creator || room.private_call || member.address.id.to_string() == room.own_id {
        return None;
    }
    let room_id = room.id.clone()?;
    let active = room.admission_delegations.iter().any(|decision| {
        decision.member == member.address.id
            && decision.may_admit
            && decision.expires_at > crate::networking::room::timestamp()
    });
    let revoked = room
        .access_decisions
        .iter()
        .any(|decision| decision.member == member.address.id && decision.revoked);
    if interface
        .add_enabled(
            active || !revoked,
            egui::Button::new(if active {
                "Отозвать право подтверждать вход"
            } else {
                "Разрешить подтверждать вход на 7 дней"
            }),
        )
        .clicked()
    {
        interface.close();
        Some(Action::SetAdmissionDelegation {
            room_id,
            member: member.address.id,
            may_admit: !active,
        })
    } else {
        None
    }
}
