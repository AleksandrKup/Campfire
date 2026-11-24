use super::Campfire;
use crate::networking::room::{Command, InvitationLifetime, Invite};
use crate::ui::{message_time, theme::danger_color};
use eframe::egui;

pub(super) const INVITATION_PROGRESS: &str = "Создаём приглашение…";

impl Campfire {
    pub(super) fn draw_invitation_dialog(&mut self, context: &egui::Context) {
        let mut open = true;
        crate::ui::dialog::window(context, "Пригласить друзей")
            .open(&mut open)
            .collapsible(false)
            .default_width(440.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(context, |interface| {
                interface.label(format!("Комната «{}»", self.room.name));
                if self.room.private_call {
                    interface.label("Код доступен только первоначально выбранным ключам. Для другого состава создайте новый приватный звонок.");
                } else {
                    interface.label("Отправь это приглашение своим друзьям");
                    interface.label("Действующее приглашение открывает комнату автоматически. Скопируйте ссылку, пока участники в комнате, чтобы добавить их маршруты для входа без владельца.");
                }
                let expired = self.draw_invitation_options(interface);
                let waiting_for_address = matches!(
                    self.room.router_mapping_status,
                    Some(crate::networking::room::PortMappingStatus::Pending),
                );
                if waiting_for_address {
                    interface.weak("Получаем внешний адрес для приглашения…");
                }
                self.draw_room_access_controls(interface);
                self.draw_admission_delegations(interface);
                let automatic_admission = Invite::parse(&self.room.invite_output)
                    .is_ok_and(|invite| invite.validity.automatic_admission);
                if !self.room.private_call && (automatic_admission || self.can_confirm_admission()) && interface.add_enabled(!expired && !waiting_for_address, egui::Button::new("Подготовить приглашение через этот ПК")).clicked() {
                    self.actions.push(super::Action::PrepareOrganizerInvitation);
                }
                let mut code = self.room.invite_output.clone();
                egui::ScrollArea::vertical()
                    .id_salt("room_invitation_code")
                    .max_height(120.0)
                    .show(interface, |interface| {
                        interface.add(
                            egui::TextEdit::multiline(&mut code)
                                .desired_rows(4)
                                .desired_width(f32::INFINITY),
                        );
                    });
                if interface
                    .add_enabled(!expired && !waiting_for_address, egui::Button::new("Скопировать приглашение"))
                    .clicked()
                {
                    match Invite::parse(&self.room.invite_output).and_then(|mut invite| {
                        invite.include_participants(self.room.members.iter().map(|member| &member.address));
                        invite.encode()
                    }) {
                        Ok(code) => {
                            context.copy_text(code);
                            self.status = "Приглашение скопировано".into();
                        }
                        Err(error) => self.status = error.to_string(),
                    }
                }
            });
        self.invite_dialog &= open;
    }

    fn draw_invitation_options(&mut self, interface: &mut egui::Ui) -> bool {
        let Ok(invite) = Invite::parse(&self.room.invite_output) else {
            return true;
        };
        let expired = invite.is_expired();
        if expired {
            interface.colored_label(danger_color(), "Срок приглашения истёк");
        } else {
            let deadline = message_time::format_local_date_time(
                invite.validity.expires_at,
                jiff::tz::TimeZone::system(),
            );
            interface.label(format!("Действует до {deadline}"));
        }
        if invite.host.id.to_string() != self.room.own_id {
            interface.label("Новое приглашение может выдать создатель комнаты.");
            return expired;
        }
        if self.room.private_call {
            self.room.invitation_lifetime = InvitationLifetime::OneHour;
            interface.label(
                "Новое приглашение действует 1 час и сохраняет первоначальный состав звонка.",
            );
        } else {
            interface.horizontal(|interface| {
                interface.label("Срок нового приглашения");
                egui::ComboBox::from_id_salt("invitation_lifetime")
                    .selected_text(self.room.invitation_lifetime.label())
                    .show_ui(interface, |interface| {
                        for lifetime in InvitationLifetime::ALL {
                            interface.selectable_value(
                                &mut self.room.invitation_lifetime,
                                lifetime,
                                lifetime.label(),
                            );
                        }
                    });
            });
        }
        if interface.button("Выдать новое приглашение").clicked() {
            let queued = self.room.handle.as_ref().is_some_and(|handle| {
                handle
                    .commands
                    .try_send(Command::CreateInvitation(self.room.invitation_lifetime))
                    .is_ok()
            });
            self.status = if queued {
                INVITATION_PROGRESS
            } else {
                "Не удалось создать приглашение. Попробуйте ещё раз"
            }
            .into();
        }
        interface.label("Ранее выданные приглашения работают до своего срока.");
        expired
    }
}
