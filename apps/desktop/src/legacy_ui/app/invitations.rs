use super::Campfire;
use crate::localization::tr;
use crate::networking::room::{Command, InvitationLifetime, Invite};
use crate::ui::{message_time, theme::danger_color};
use eframe::egui;

pub(super) const INVITATION_PROGRESS: &str = "Создаём приглашение…";

impl Campfire {
    pub(super) fn draw_invitation_dialog(&mut self, context: &egui::Context) {
        let mut open = true;
        crate::ui::dialog::window(context, tr!(invite_friends))
            .id(egui::Id::new("room_invitation"))
            .open(&mut open)
            .collapsible(false)
            .default_width(440.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(context, |interface| {
                interface.label(tr!(room, self.room.name));
                if self.room.private_call {
                    interface.label(tr!(the_code_is_available_only_to_the_original_invitees));
                } else {
                    interface.label(tr!(send_this_invite_to_your_friends));
                    interface.label(tr!(
                        a_valid_invite_grants_access_automatically_copy_the_link
                    ));
                }
                let expired = self.draw_invitation_options(interface);
                let waiting_for_address = matches!(
                    self.room.router_mapping_status,
                    Some(crate::networking::room::PortMappingStatus::Pending),
                );
                if waiting_for_address {
                    interface.weak(tr!(getting_the_public_address_for_the_invite));
                }
                self.draw_room_access_controls(interface);
                self.draw_admission_delegations(interface);
                let automatic_admission = Invite::parse(&self.room.invite_output)
                    .is_ok_and(|invite| invite.validity.automatic_admission);
                if !self.room.private_call
                    && (automatic_admission || self.can_confirm_admission())
                    && interface
                        .add_enabled(
                            !expired && !waiting_for_address,
                            egui::Button::new(tr!(prepare_an_invite_through_this_pc)),
                        )
                        .clicked()
                {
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
                    .add_enabled(
                        !expired && !waiting_for_address,
                        egui::Button::new(tr!(copy_invite)),
                    )
                    .clicked()
                {
                    match Invite::parse(&self.room.invite_output).and_then(|mut invite| {
                        invite.include_participants(
                            self.room.members.iter().map(|member| &member.address),
                        );
                        invite.encode()
                    }) {
                        Ok(code) => {
                            context.copy_text(code);
                            self.status = tr!(invite_copied).into();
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
            interface.colored_label(danger_color(), tr!(invite_expired));
        } else {
            let deadline = message_time::format_local_date_time(
                invite.validity.expires_at,
                jiff::tz::TimeZone::system(),
            );
            interface.label(tr!(expires, deadline = deadline));
        }
        if invite.host.id.to_string() != self.room.own_id {
            interface.label(tr!(the_room_owner_can_issue_a_new_invite));
            return expired;
        }
        if self.room.private_call {
            self.room.invitation_lifetime = InvitationLifetime::OneHour;
            interface.label(tr!(a_new_invite_lasts_1_hour_and_keeps_the));
        } else {
            interface.horizontal(|interface| {
                interface.label(tr!(new_invite_lifetime));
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
        if interface.button(tr!(issue_a_new_invite)).clicked() {
            let queued = self.room.handle.as_ref().is_some_and(|handle| {
                handle
                    .commands()
                    .try_send(Command::CreateInvitation(self.room.invitation_lifetime))
                    .is_ok()
            });
            self.status = if queued {
                INVITATION_PROGRESS
            } else {
                tr!(could_not_create_an_invite_try_again)
            }
            .into();
        }
        interface.label(tr!(existing_invites_remain_valid_until_they_expire));
        expired
    }
}
