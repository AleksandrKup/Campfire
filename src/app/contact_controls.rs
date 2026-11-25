use super::{Action, Campfire, Settings};
use crate::call_states::CallTarget;
use crate::localization::tr;
use crate::networking::contacts::Friend;
use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(super) struct BlockedContact {
    pub(super) name: String,
    room_peer: String,
}

impl Settings {
    pub(super) fn blocks_room_peer(&self, peer: &str) -> bool {
        self.blocked_contacts
            .values()
            .any(|blocked| blocked.room_peer == peer)
    }

    pub(super) fn accepts_contact(&self, identity: &str) -> bool {
        !self.blocked_contacts.contains_key(identity)
            && self
                .friends
                .iter()
                .any(|friend| friend.address.id.to_string() == identity)
    }

    fn remove_contact(&mut self, identity: &str, block: bool) -> Option<Friend> {
        let index = self
            .friends
            .iter()
            .position(|friend| friend.address.id.to_string() == identity)?;
        let friend = self.friends.remove(index);
        self.favorite_friends.remove(identity);
        if block {
            self.blocked_contacts.insert(
                identity.to_owned(),
                BlockedContact {
                    name: friend.name.clone(),
                    room_peer: friend.room_peer.clone(),
                },
            );
        }
        Some(friend)
    }
}

impl Campfire {
    pub(super) fn remove_contact(&mut self, identity: &str, block: bool) {
        let Some(friend) = self.settings.remove_contact(identity, block) else {
            return;
        };
        let targets = [
            CallTarget::Contact(identity.to_owned()),
            CallTarget::RoomPeer(friend.room_peer.clone()),
        ];
        for target in targets {
            if self
                .call
                .incoming_call
                .as_ref()
                .is_some_and(|call| call.target == target)
            {
                self.call.incoming_call = None;
                if let Some(audio) = &self.call.audio {
                    audio.remove_peer("__ring");
                }
            }
            if let Some(signal) = self.call.outgoing_calls.cancel(&target) {
                let _ = self.send_call_outcome(&target, Some(signal.call_id), signal.outcome);
            }
            self.call.outgoing_calls.entries.remove(&target);
        }
        if self.call.pending_friend_call.as_deref() == Some(identity) {
            self.call.pending_friend_call = None;
            self.call.pending_voice_channel = None;
        }
        self.friend_online.remove(identity);
        self.friend_presences.remove(identity);
        self.friend_avatars.remove(identity);
        self.settings
            .friend_requests
            .revoke_contact(friend.address.id);
        self.friend_request = None;
        self.contact_list_dirty = true;
        self.status = if block {
            tr!(contact_blocked)
        } else {
            tr!(friend_removed)
        }
        .into();
        self.save_settings();
    }

    pub(super) fn draw_contact_removal(&mut self, context: &egui::Context) {
        if self.call.incoming_call.is_some()
            || self.friend_request.is_some()
            || self.settings_dialog
        {
            return;
        }
        let Some((identity, block)) = self.contact_removal.clone() else {
            return;
        };
        let Some(friend) = self
            .settings
            .friends
            .iter()
            .find(|friend| friend.address.id.to_string() == identity)
        else {
            self.contact_removal = None;
            return;
        };
        let name = friend.name.clone();
        let dialog = crate::ui::dialog::modal(egui::Id::new("contact_removal_confirmation")).show(
            context,
            |interface| {
                interface.set_width(460.0);
                interface.heading(if block {
                    tr!(block_contact)
                } else {
                    tr!(remove_friend_2)
                });
                interface.label(tr!(contact, name = name));
                interface.label(if block {
                    tr!(friend_requests_and_direct_calls_from_this_key_will)
                } else {
                    tr!(direct_calls_and_status_sharing_will_stop_becoming_friends)
                });
                interface.label(tr!(history_and_files_are_kept_messages_and_voice_in));
                interface.horizontal(|interface| {
                    if interface
                        .button(if block {
                            tr!(block)
                        } else {
                            tr!(remove_friend)
                        })
                        .clicked()
                    {
                        self.actions.push(Action::RemoveContact {
                            id: identity.clone(),
                            block,
                        });
                        self.contact_removal = None;
                    }
                    if interface.button(tr!(cancel)).clicked() {
                        self.contact_removal = None;
                    }
                });
            },
        );
        if dialog.should_close() {
            self.contact_removal = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocking_survives_reload_and_unblocking_does_not_restore_authorization() {
        let identity = iroh::SecretKey::generate().public();
        let friend = Friend {
            name: "Друг".into(),
            address: identity.into(),
            room_peer: "room-key".into(),
            token: "secret-token".into(),
        };
        let mut settings = Settings::default();
        settings.friends.push(friend);
        settings.favorite_friends.insert(identity.to_string());
        settings.voice_volumes.insert("room-key".into(), 175);
        settings
            .remove_contact(&identity.to_string(), true)
            .unwrap();
        let json = serde_json::to_string(&settings).unwrap();
        assert!(!json.contains("secret-token"));
        let mut restored: Settings = serde_json::from_str(&json).unwrap();
        assert!(restored.blocks_room_peer("room-key"));
        assert!(!restored.accepts_contact(&identity.to_string()));
        assert!(restored.favorite_friends.is_empty());
        assert_eq!(restored.voice_volumes["room-key"], 175);
        restored.blocked_contacts.remove(&identity.to_string());
        assert!(!restored.blocks_room_peer("room-key"));
        assert!(!restored.accepts_contact(&identity.to_string()));
        assert!(
            restored
                .remove_contact(&identity.to_string(), false)
                .is_none()
        );
    }
}
