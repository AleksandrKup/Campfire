use super::{Action, Campfire};
use crate::localization::tr;
use crate::{call_states::CallTarget, networking::room::Command};
use eframe::egui;
use std::collections::BTreeSet;

pub(super) struct CallSelection {
    room_id: String,
    selected: BTreeSet<CallTarget>,
}

struct Candidate {
    target: CallTarget,
    name: String,
    in_room: bool,
}

fn candidates_for(
    settings: &super::Settings,
    members: &[crate::networking::room::Member],
    own_id: &str,
    online: &std::collections::HashMap<String, bool>,
    outgoing: &crate::call_states::OutgoingCalls,
) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for member in members {
        let id = member.address.id.to_string();
        let target = CallTarget::RoomPeer(id.clone());
        if id != own_id
            && !member.presence.voice
            && !settings.blocks_room_peer(&id)
            && !outgoing.active(&target)
        {
            candidates.push(Candidate {
                target,
                name: member.name.clone(),
                in_room: true,
            });
        }
    }
    for friend in &settings.friends {
        let id = friend.address.id.to_string();
        let target = CallTarget::Contact(id.clone());
        let in_room = members.iter().any(|member| {
            member.address.id.to_string() == friend.room_peer
                || member
                    .contact
                    .as_ref()
                    .is_some_and(|address| address.id == friend.address.id)
        });
        if !in_room
            && settings.accepts_contact(&id)
            && online.get(&id) == Some(&true)
            && !outgoing.active(&target)
        {
            candidates.push(Candidate {
                target,
                name: friend.name.clone(),
                in_room: false,
            });
        }
    }
    candidates.sort_by_cached_key(|candidate| {
        (
            !candidate.in_room,
            candidate.name.to_lowercase(),
            candidate.target.clone(),
        )
    });
    candidates
}

impl Campfire {
    fn call_candidates(&self) -> Vec<Candidate> {
        candidates_for(
            &self.settings,
            &self.room.members,
            &self.room.own_id,
            &self.friend_online,
            &self.call.outgoing_calls,
        )
    }

    pub(super) fn open_call_selection(&mut self) {
        if let Some(room_id) = &self.room.id {
            self.call.selection = Some(CallSelection {
                room_id: room_id.clone(),
                selected: BTreeSet::new(),
            });
        }
    }

    pub(super) fn draw_call_selection(&mut self, context: &egui::Context) {
        let Some(mut selection) = self.call.selection.take() else {
            return;
        };
        if self.room.id.as_deref() != Some(&selection.room_id) || self.room.handle.is_none() {
            return;
        }
        let candidates = self.call_candidates();
        selection.selected.retain(|target| {
            candidates
                .iter()
                .any(|candidate| &candidate.target == target)
        });
        let mut open = true;
        let mut submitted = false;
        let mut private_submission = None;
        crate::ui::dialog::window(context, tr!(who_to_call))
            .id(egui::Id::new("call_recipient_selection"))
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(context, |interface| {
                interface.label(tr!(room, self.room.name));
                interface.label(tr!(only_selected_people_will_ring_everyone_in_the_room));
                if candidates.is_empty() {
                    interface.label(tr!(there_is_no_one_to_call_members_are_already));
                }
                interface.horizontal(|interface| {
                    if interface.button(tr!(select_all)).clicked() {
                        selection.selected = candidates
                            .iter()
                            .map(|candidate| candidate.target.clone())
                            .collect();
                    }
                    if interface.button(tr!(clear_selection)).clicked() {
                        selection.selected.clear();
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("call_candidates")
                    .max_height((context.content_rect().height() - 500.0).clamp(48.0, 300.0))
                    .min_scrolled_height(0.0)
                    .show(interface, |interface| {
                        for candidate in &candidates {
                            interface.push_id(&candidate.target, |interface| {
                                let mut selected = selection.selected.contains(&candidate.target);
                                let location = if candidate.in_room {
                                    tr!(in_the_room)
                                } else {
                                    tr!(friend_online)
                                };
                                if interface
                                    .checkbox(
                                        &mut selected,
                                        format!("{} · {location}", candidate.name),
                                    )
                                    .changed()
                                {
                                    if selected {
                                        selection.selected.insert(candidate.target.clone());
                                    } else {
                                        selection.selected.remove(&candidate.target);
                                    }
                                }
                            });
                        }
                    });
                if interface
                    .add_enabled(
                        !selection.selected.is_empty() && self.call.queued_room_call.is_none(),
                        egui::Button::new(tr!(call_selected, selection.selected.len())),
                    )
                    .clicked()
                {
                    submitted = true;
                }
                let private_friends = self.private_call_friend_ids(&selection.selected);
                if interface
                    .add_enabled(
                        private_friends
                            .as_ref()
                            .is_some_and(|friends| !friends.is_empty()),
                        egui::Button::new(tr!(start_private_call_with_selected)),
                    )
                    .on_hover_text(tr!(
                        a_temporary_call_available_only_to_the_selected_confirmed
                    ))
                    .clicked()
                {
                    private_submission = private_friends;
                }
            });
        if let Some(friends) = private_submission {
            self.actions.push(Action::PrivateCall(friends));
        } else if submitted {
            self.actions.push(Action::StartSelectedCall {
                room_id: selection.room_id,
                targets: selection.selected.into_iter().collect(),
            });
        } else if open && !context.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.call.selection = Some(selection);
        }
    }

    pub(super) fn start_selected_call(
        &mut self,
        room_id: &str,
        targets: Vec<CallTarget>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.room.id.as_deref() == Some(room_id),
            tr!(the_room_changed_select_recipients_again)
        );
        anyhow::ensure!(
            self.call.queued_room_call.is_none(),
            tr!(the_previous_call_is_still_being_sent)
        );
        let candidates = self.call_candidates();
        let selected: BTreeSet<_> = targets
            .into_iter()
            .filter(|target| {
                candidates
                    .iter()
                    .any(|candidate| &candidate.target == target)
            })
            .collect();
        anyhow::ensure!(!selected.is_empty(), tr!(selected_members_are_unavailable));
        self.join_voice_channel()?;
        let peers: BTreeSet<_> = selected
            .iter()
            .filter_map(|target| match target {
                CallTarget::RoomPeer(id) => Some(id.clone()),
                CallTarget::Contact(_) => None,
            })
            .collect();
        if !peers.is_empty() {
            let call_id = crate::networking::room::random_id();
            self.room
                .handle
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!(tr!(room_disconnected)))?
                .commands
                .try_send(Command::Ring {
                    channel: self.call.voice_channel,
                    call_id: call_id.clone(),
                    recipients: Some(peers),
                })?;
            self.call.queued_room_call = Some(call_id);
        }
        let mut failures = Vec::new();
        for target in selected {
            if let CallTarget::Contact(id) = target
                && let Err(error) = self.call_friend(id)
            {
                failures.push(error.to_string());
            }
        }
        if !failures.is_empty() {
            self.status = tr!(some_calls_failed_to_send, failures.join("; "));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::networking::{
        contacts::Friend,
        room::{Member, Presence},
    };

    #[test]
    fn candidates_deduplicate_contact_identity_and_exclude_self_voice_offline_blocked_and_pending()
    {
        let address =
            |index| iroh::EndpointAddr::new(iroh::SecretKey::from_bytes(&[index; 32]).public());
        let mut members: Vec<_> = (1..=5)
            .map(|index| Member {
                structured_calls: true,
                name: "Одинаковое имя".into(),
                address: address(index),
                presence: Presence {
                    voice: index == 3,
                    ..Default::default()
                },
                contact: (index == 2).then(|| address(9)),
            })
            .collect();
        let own_id = members[0].address.id.to_string();
        let mut settings = super::super::Settings {
            friends: (6..=10)
                .map(|index| Friend {
                    name: "Одинаковое имя".into(),
                    address: address(index),
                    room_peer: "old-room-key".into(),
                    token: "synthetic-token".into(),
                })
                .collect(),
            ..Default::default()
        };
        for (identity, peer) in [
            (address(8).id.to_string(), "unused".into()),
            (
                "blocked-room-contact".into(),
                members[3].address.id.to_string(),
            ),
        ] {
            settings.blocked_contacts.insert(
                identity,
                serde_json::from_value(serde_json::json!({
                    "name": "Blocked", "room_peer": peer,
                }))
                .unwrap(),
            );
        }
        let mut online: std::collections::HashMap<_, _> = settings
            .friends
            .iter()
            .map(|friend| {
                (
                    friend.address.id.to_string(),
                    friend.address.id != address(7).id,
                )
            })
            .collect();
        let mut outgoing = crate::call_states::OutgoingCalls::default();
        for target in [
            CallTarget::RoomPeer(members[4].address.id.to_string()),
            CallTarget::Contact(address(10).id.to_string()),
        ] {
            outgoing.start(
                target,
                "Pending".into(),
                crate::networking::room::random_id(),
                std::time::Instant::now(),
                Some(true),
            );
        }
        let targets = |members: &[Member], online: &std::collections::HashMap<String, bool>| {
            candidates_for(&settings, members, &own_id, online, &outgoing)
                .into_iter()
                .map(|candidate| candidate.target)
                .collect::<Vec<_>>()
        };
        let room_target = CallTarget::RoomPeer(members[1].address.id.to_string());
        assert_eq!(
            targets(&members, &online),
            vec![
                room_target.clone(),
                CallTarget::Contact(address(6).id.to_string())
            ]
        );
        online.insert(address(6).id.to_string(), false);
        assert_eq!(targets(&members, &online), vec![room_target]);
        members[1].presence.voice = true;
        assert!(targets(&members, &online).is_empty());
    }
}
