use super::{Action, Campfire, RoomEntry};
use crate::localization::tr;
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::{Panel, menu};
use crate::ui::theme::{muted_text_color, sidebar_color, success_color};
use eframe::egui::{self, RichText};
use std::collections::HashMap;
use std::time::Instant;

impl Campfire {
    pub(super) fn draw_profile_dock(&mut self, interface: &mut egui::Ui) {
        if self.call.in_voice || self.sharing.is_some() || !self.players.is_empty() {
            interface.horizontal(|interface| {
                let status_width =
                    (interface.available_width() - 68.0 - 2.0 * interface.spacing().item_spacing.x)
                        .max(1.0);
                let status = if self.call.in_voice {
                    tr!(voice_connected)
                } else {
                    tr!(stream)
                };
                interface
                    .add_sized(
                        egui::vec2(status_width, 34.0),
                        egui::Label::new(RichText::new(status).color(success_color())).truncate(),
                    )
                    .on_hover_text(status);
                interface.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |interface| {
                        if (self.call.in_voice || self.sharing.is_some())
                            && controls::icon_button(interface, Icon::Hangup, true, tr!(leave_call))
                                .clicked()
                        {
                            self.actions.push(Action::EndCall);
                        }
                        if controls::icon_button(
                            interface,
                            Icon::Share,
                            self.sharing.is_some(),
                            tr!(share_screen),
                        )
                        .clicked()
                        {
                            self.actions.push(if self.sharing.is_some() {
                                Action::StopShare
                            } else {
                                Action::ShowShare
                            });
                        }
                    },
                );
            });
            interface.add_space(3.0);
        }
        interface.horizontal(|interface| {
            self.draw_own_avatar(interface, 32.0, self.room.last_presence.speaking);
            interface.vertical(|interface| {
                interface.spacing_mut().item_spacing.y = 1.0;
                if crate::ui::profile_card::name_button(interface, &self.settings.name) {
                    self.profile_card = Some(crate::ui::profile_card::ProfileCard::new(
                        self.settings.name.clone(),
                        self.room.own_id.parse().ok(),
                        self.contact_address.as_ref().map(|address| address.id),
                    ));
                }
                let mode = self.settings.profile_presence.mode;
                interface.menu_button(
                    RichText::new(mode.label())
                        .size(12.0)
                        .color(crate::ui::presence::color(mode)),
                    |interface| {
                        for choice in crate::profile_presence::PresenceMode::ALL {
                            if interface
                                .selectable_value(
                                    &mut self.settings.profile_presence.mode,
                                    choice,
                                    choice.label(),
                                )
                                .changed()
                            {
                                self.settings_changed_at = Some(Instant::now());
                                interface.close();
                            }
                        }
                        if !self.settings.profile_presence.status.is_empty() {
                            interface.separator();
                            interface.label(&self.settings.profile_presence.status);
                        }
                        if interface.button(tr!(edit_custom_status)).clicked() {
                            self.settings_page = crate::ui::settings::SettingsPage::Profile;
                            self.settings_dialog = true;
                            interface.close();
                        }
                    },
                );
            });
        });
        interface.horizontal(|interface| {
            if controls::icon_button(
                interface,
                Icon::Microphone,
                self.call.muted,
                tr!(microphone),
            )
            .clicked()
            {
                self.actions.push(Action::ToggleMute);
            }
            if controls::icon_button(interface, Icon::Sound, self.call.deafened, tr!(sound))
                .clicked()
            {
                self.actions.push(Action::ToggleDeafen);
            }
            if controls::toolbar_icon(
                interface,
                Icon::Settings,
                self.settings_dialog,
                false,
                tr!(settings),
            )
            .clicked()
            {
                self.settings_dialog = true;
            }
        });
    }

    pub(super) fn member_list(&mut self, interface: &mut egui::Ui) -> (egui::Rect, f32) {
        let can_manage_access = self.is_room_creator();
        let talk = self.active_talk_shortcut();
        let maximum =
            crate::ui::panel_widths::PanelWidths::member_maximum(interface.available_width());
        let panel = egui::Panel::right("members")
            .exact_size(self.settings.panel_widths.members.min(maximum))
            .resizable(false)
            .frame(egui::Frame::new().fill(sidebar_color()).inner_margin(12))
            .show(interface, |interface| {
                interface.add_space(15.0);
                Panel::Members.heading(
                    interface,
                    RichText::new(tr!(members, self.room.members.len()))
                        .size(13.0)
                        .color(muted_text_color()),
                );
                interface.add_space(12.0);
                egui::ScrollArea::vertical().show(interface, |interface| {
                    for member in &self.room.members {
                        let id = member.address.id.to_string();
                        let pending_friend = self.has_pending_friend(&id);
                        let member_row = interface.horizontal_top(|interface| {
                            self.room.avatars.show(
                                interface,
                                &member.name,
                                &id,
                                32.0,
                                member.presence.speaking,
                            );
                            interface.vertical(|interface| {
                                if crate::ui::profile_card::name_button(interface, &member.name) {
                                    let contact_identity = self
                                        .contact_address
                                        .as_ref()
                                        .filter(|_| id == self.room.own_id)
                                        .map(|address| address.id);
                                    self.profile_card =
                                        Some(crate::ui::profile_card::ProfileCard::new(
                                            member.name.clone(),
                                            Some(member.address.id),
                                            contact_identity,
                                        ));
                                }
                                let activity = if member.presence.sharing {
                                    Some(tr!(sharing_a_screen))
                                } else if member.presence.muted {
                                    Some(tr!(microphone_muted))
                                } else if member.presence.voice {
                                    Some(tr!(in_voice_chat))
                                } else {
                                    None
                                };
                                if let Some(activity) = activity {
                                    interface.label(RichText::new(activity).size(10.0).color(
                                        if member.presence.sharing {
                                            success_color()
                                        } else {
                                            muted_text_color()
                                        },
                                    ));
                                }
                                crate::ui::presence::show(
                                    interface,
                                    &member.presence.profile.in_shared_room(),
                                    true,
                                );
                                if id != self.room.own_id {
                                    crate::ui::connection_status::show(
                                        interface,
                                        self.room.connection_status.get(&id).copied(),
                                    );
                                    if self
                                        .settings
                                        .friends
                                        .iter()
                                        .any(|friend| friend.room_peer == id)
                                    {
                                        interface.label(
                                            RichText::new(tr!(friend))
                                                .size(10.0)
                                                .color(success_color()),
                                        );
                                    } else if self.settings.blocks_room_peer(&id) {
                                        interface.small(tr!(contact_blocked));
                                    } else if pending_friend {
                                        interface.small(tr!(request_sent));
                                    } else if interface
                                        .add_enabled(
                                            member.contact.is_some()
                                                && self.contact_address.is_some(),
                                            egui::Button::new(tr!(add_friend)).small(),
                                        )
                                        .clicked()
                                    {
                                        self.actions.push(Action::AddFriend(id.clone()));
                                    }
                                }
                            });
                        });
                        if id != self.room.own_id {
                            let menu_id = interface.make_persistent_id(("voice_volume_menu", &id));
                            menu::over_children(
                                interface,
                                &member_row.response,
                                menu_id,
                                &tr!(member_actions, member.name),
                                talk,
                                |interface| {
                                    if let Some(action) =
                                        super::room_delegations::member_management_button(
                                            interface,
                                            &self.room,
                                            member,
                                            can_manage_access,
                                        )
                                    {
                                        self.actions.push(action);
                                    }
                                    if super::room_access::revoke_button(
                                        interface,
                                        member,
                                        can_manage_access,
                                    ) {
                                        self.actions.push(Action::SetMemberAccess {
                                            member: member.address.id,
                                            revoked: true,
                                        });
                                    }
                                    if voice_volume_controls(
                                        interface,
                                        &mut self.settings.voice_volumes,
                                        &id,
                                    ) {
                                        self.actions.push(Action::VoiceVolume(id.clone()));
                                    }
                                },
                            );
                        }
                        interface.add_space(9.0);
                    }
                });
            });
        (panel.response.rect, maximum)
    }

    fn draw_friend_actions(
        &mut self,
        interface: &mut egui::Ui,
        friend: &crate::networking::contacts::Friend,
        is_online: bool,
        is_favorite: bool,
    ) {
        let friend_id = friend.address.id.to_string();

        interface.menu_button(tr!(more), |interface| {
            if interface
                .add_enabled(is_online, egui::Button::new(tr!(private_call)))
                .on_hover_text(tr!(a_temporary_call_available_only_to_invited_contacts))
                .clicked()
            {
                self.actions
                    .push(Action::PrivateCall(vec![friend_id.clone()]));
                interface.close();
            }
            interface.separator();
            for (label, block) in [(tr!(remove_friend), false), (tr!(block), true)] {
                if interface.button(label).clicked() {
                    self.actions.push(Action::ConfirmContactRemoval {
                        id: friend_id.clone(),
                        block,
                    });
                    interface.close();
                }
            }
        });
        if interface
            .small_button(if is_favorite { "★" } else { "☆" })
            .on_hover_text(if is_favorite {
                tr!(remove_from_favorites)
            } else {
                tr!(add_to_favorites)
            })
            .clicked()
        {
            self.actions
                .push(Action::ToggleFavorite(friend.address.id.to_string()));
        }
        interface.menu_button(tr!(volume), |interface| {
            if voice_volume_controls(
                interface,
                &mut self.settings.voice_volumes,
                &friend.room_peer,
            ) {
                self.actions
                    .push(Action::VoiceVolume(friend.room_peer.clone()));
            }
        });
        if interface.button(tr!(call)).clicked() {
            self.actions.push(Action::CallFriend(friend_id.clone()));
        }
        if interface
            .button(if self.direct_chat.has_unread(friend.address.id) {
                tr!(new_message)
            } else {
                tr!(message)
            })
            .clicked()
        {
            self.open_direct_chat(friend.address.id);
        }
    }

    pub(super) fn draw_friend_list(&mut self, interface: &mut egui::Ui) {
        use crate::ui::friend_views::{
            FriendFilter, friends_visible_through_room, visible_friends,
        };
        let room_friends = friends_visible_through_room(
            &self.settings.friends,
            &self.friend_online,
            &self.friend_presences,
            &self.room.members,
            &self.room.own_id,
        );
        let mut visible_online = self.friend_online.clone();
        visible_online.extend(room_friends.iter().cloned().map(|id| (id, true)));
        let online_count = self
            .settings
            .friends
            .iter()
            .filter(|friend| visible_online.get(&friend.address.id.to_string()) == Some(&true))
            .count();
        egui::Frame::new()
            .inner_margin(24)
            .show(interface, |interface| {
                interface.horizontal_wrapped(|interface| {
                    interface.heading(tr!(friends));
                    if interface
                        .add(egui::Button::new(tr!(missed_calls)).frame_when_inactive(false))
                        .clicked()
                    {
                        self.missed_calls_dialog = true;
                    }
                });
                if !self.settings.blocked_contacts.is_empty() {
                    interface.collapsing(
                        tr!(blocked_contacts, self.settings.blocked_contacts.len()),
                        |interface| {
                            interface
                                .label(tr!(unblocking_lets_this_contact_send_you_a_new_friend));
                            let mut contacts: Vec<_> =
                                self.settings.blocked_contacts.iter().collect();
                            contacts.sort_by_key(|(identity, blocked)| {
                                (blocked.name.to_lowercase(), *identity)
                            });
                            for (identity, blocked) in contacts {
                                interface.horizontal(|interface| {
                                    interface.label(&blocked.name);
                                    if interface.button(tr!(unblock)).clicked() {
                                        self.actions.push(Action::UnblockContact(identity.clone()));
                                    }
                                });
                            }
                        },
                    );
                }
                self.draw_friend_requests(interface);
                interface.label(
                    RichText::new(tr!(
                        online_total,
                        self.settings.friends.len(),
                        online_count = online_count
                    ))
                    .color(muted_text_color()),
                );
                interface.add(
                    egui::TextEdit::singleline(&mut self.friend_search)
                        .hint_text(tr!(find_a_friend))
                        .desired_width(320.0),
                );
                let mut filter_changed = false;
                interface.horizontal_wrapped(|interface| {
                    for (filter, label) in [
                        (FriendFilter::All, tr!(all)),
                        (FriendFilter::Online, tr!(online)),
                        (FriendFilter::Favorites, tr!(favorites)),
                    ] {
                        filter_changed |= interface
                            .selectable_value(&mut self.settings.friend_filter, filter, label)
                            .changed();
                    }
                });
                if filter_changed {
                    self.settings_changed_at = Some(Instant::now());
                }
                interface.add_space(15.0);
                if self.settings.friends.is_empty() {
                    interface.label(tr!(no_friends_yet));
                    let instructions = tr!(join_a_shared_room_and_choose_add_friend_next);
                    interface.label(RichText::new(instructions).color(muted_text_color()));
                    if interface.button(tr!(join_room)).clicked() {
                        self.room_entry = RoomEntry::Join;
                        self.room_dialog = true;
                    }
                }
                let friends = visible_friends(
                    &self.settings.friends,
                    &visible_online,
                    &self.settings.favorite_friends,
                    &self.friend_search,
                    self.settings.friend_filter,
                );
                if !self.settings.friends.is_empty() && friends.is_empty() {
                    interface.label(tr!(no_friends_match_your_search_and_filter));
                }
                egui::ScrollArea::vertical().show(interface, |interface| {
                    for friend in friends {
                        let friend_id = friend.address.id.to_string();
                        let is_online = self.friend_online.get(&friend_id) == Some(&true);
                        let is_favorite = self
                            .settings
                            .favorite_friends
                            .contains(&friend.address.id.to_string());
                        let presence = self
                            .friend_presences
                            .get(&friend_id)
                            .cloned()
                            .unwrap_or_default();
                        egui::Frame::new()
                            .inner_margin(12)
                            .show(interface, |interface| {
                                let compact = interface.available_width() < 720.0;
                                interface.horizontal(|interface| {
                                    self.friend_avatars.images.show(
                                        interface,
                                        &friend.name,
                                        &friend_id,
                                        42.0,
                                        false,
                                    );
                                    let identity_width = (interface.available_width()
                                        - if compact { 0.0 } else { 380.0 })
                                    .max(1.0);
                                    interface.allocate_ui_with_layout(
                                        egui::vec2(identity_width, 42.0),
                                        egui::Layout::top_down(egui::Align::Min),
                                        |interface| {
                                            if crate::ui::profile_card::name_button(
                                                interface,
                                                &friend.name,
                                            ) {
                                                self.profile_card = Some(
                                                    crate::ui::profile_card::ProfileCard::new(
                                                        friend.name.clone(),
                                                        friend.room_peer.parse().ok(),
                                                        Some(friend.address.id),
                                                    ),
                                                );
                                            }
                                            if room_friends.contains(&friend_id) {
                                                interface.colored_label(
                                                    success_color(),
                                                    tr!(in_this_room),
                                                );
                                            } else {
                                                crate::ui::presence::show(
                                                    interface, &presence, is_online,
                                                );
                                            }
                                        },
                                    );
                                    if !compact {
                                        interface.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |interface| {
                                                self.draw_friend_actions(
                                                    interface,
                                                    &friend,
                                                    is_online,
                                                    is_favorite,
                                                )
                                            },
                                        );
                                    }
                                });
                                if compact {
                                    interface.add_space(5.0);
                                    interface.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center)
                                            .with_main_wrap(true),
                                        |interface| {
                                            self.draw_friend_actions(
                                                interface,
                                                &friend,
                                                is_online,
                                                is_favorite,
                                            );
                                        },
                                    );
                                }
                            });
                        interface.separator();
                    }
                });
            });
    }
}

pub(super) fn voice_volume_controls(
    interface: &mut egui::Ui,
    volumes: &mut HashMap<String, u16>,
    peer_id: &str,
) -> bool {
    interface.label(tr!(voice_volume));
    let mut percentage = volumes.get(peer_id).copied().unwrap_or(100).min(200);
    let mut changed = interface
        .add(egui::Slider::new(&mut percentage, 0..=200).suffix("%"))
        .changed();
    if interface.button(tr!(reset_to_100)).clicked() {
        percentage = 100;
        changed = true;
    }
    if changed {
        volumes.insert(peer_id.to_owned(), percentage);
    }
    changed
}
