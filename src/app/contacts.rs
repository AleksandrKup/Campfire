use super::Campfire;
use crate::call_states::{CallOutcome, CallTarget};
use crate::networking::room::Command;
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn own_contact(
        &self,
        token: String,
    ) -> anyhow::Result<crate::networking::contacts::Friend> {
        Ok(crate::networking::contacts::Friend {
            name: self.settings.name.clone(),
            address: self
                .contact_address
                .clone()
                .ok_or_else(|| anyhow::anyhow!("Список друзей ещё подключается"))?,
            room_peer: self.room.own_id.clone(),
            token,
        })
    }

    pub(super) fn store_friend(&mut self, friend: crate::networking::contacts::Friend) {
        if self
            .settings
            .blocked_contacts
            .contains_key(&friend.address.id.to_string())
            || self.settings.blocks_room_peer(&friend.room_peer)
        {
            return;
        }
        self.settings
            .friend_requests
            .finish_contact(friend.address.id);
        if let Some(saved) = self
            .settings
            .friends
            .iter_mut()
            .find(|saved_friend| saved_friend.address.id == friend.address.id)
        {
            *saved = friend;
        } else {
            self.settings.friends.push(friend);
        }
        self.save_settings();
        self.contact_list_dirty = true;
    }

    pub(super) fn poll_contacts(&mut self) {
        if self.contact_profile_dirty
            && self
                .contacts
                .commands
                .try_send(crate::networking::contacts::Command::Profile(
                    self.live_contact_profile(),
                ))
                .is_ok()
        {
            self.contact_profile_dirty = false;
        }
        if self.contact_list_dirty
            && self
                .contacts
                .commands
                .try_send(crate::networking::contacts::Command::Friends(
                    self.settings.friends.clone(),
                ))
                .is_ok()
        {
            self.contact_list_dirty = false;
        }
        while let Ok(event) = self.contacts.events.try_recv() {
            match event {
                crate::networking::contacts::Event::Ready(address) => {
                    self.contact_address = Some(address.clone());
                    if let Some(handle) = &self.room.handle {
                        let _ = handle.commands.try_send(Command::Contact(address));
                    }
                }
                crate::networking::contacts::Event::Online {
                    id,
                    online,
                    name,
                    address,
                    presence,
                    avatar_digest,
                } => {
                    if !self.settings.accepts_contact(&id) {
                        continue;
                    }
                    self.friend_online
                        .insert(id.clone(), presence.visible_to_friends(online));
                    if online && address.is_some() {
                        self.friend_avatars.observe(&id, avatar_digest, |digest| {
                            self.contacts
                                .commands
                                .try_send(crate::networking::contacts::Command::FetchAvatar {
                                    id: id.clone(),
                                    digest,
                                })
                                .is_ok()
                        });
                    }
                    if online {
                        self.friend_presences.insert(id.clone(), presence);
                    } else {
                        self.friend_presences.remove(&id);
                    }
                    if !online {
                        self.clear_disconnected_incoming(&CallTarget::Contact(id.clone()));
                    }
                    let mut changed = false;
                    if let Some(friend) = self
                        .settings
                        .friends
                        .iter_mut()
                        .find(|friend| friend.address.id.to_string() == id)
                    {
                        let name = name.chars().take(40).collect::<String>();
                        if friend.name != name {
                            friend.name = name;
                            changed = true;
                        }
                        if let Some(address) = address
                            && friend.address != address
                        {
                            friend.address = address;
                            changed = true;
                        }
                    }
                    if changed {
                        self.save_settings();
                        let _ = self.contacts.commands.try_send(
                            crate::networking::contacts::Command::Friends(
                                self.settings.friends.clone(),
                            ),
                        );
                    }
                }
                crate::networking::contacts::Event::Avatar { id, avatar } => {
                    if self.settings.accepts_contact(&id) {
                        self.friend_avatars.receive(&id, avatar);
                    }
                }
                crate::networking::contacts::Event::Call {
                    id,
                    name,
                    invite,
                    call_id,
                    channel,
                } => self.receive_call(
                    CallTarget::Contact(id),
                    name,
                    Some(invite),
                    call_id,
                    channel,
                ),
                crate::networking::contacts::Event::Answer {
                    id,
                    accepted,
                    signal,
                } => self.receive_call_answer(CallTarget::Contact(id), signal, accepted),
                crate::networking::contacts::Event::CallDelivered {
                    id,
                    call_id,
                    structured,
                } => {
                    let target = CallTarget::Contact(id);
                    if let Some(signal) = self
                        .call
                        .outgoing_calls
                        .delivered(&target, &call_id, structured)
                    {
                        let _ =
                            self.send_call_outcome(&target, Some(signal.call_id), signal.outcome);
                    }
                }
                crate::networking::contacts::Event::CallFailed { id, call_id } => self
                    .call
                    .outgoing_calls
                    .failed(&CallTarget::Contact(id), &call_id),
                crate::networking::contacts::Event::Status(status) => self.status = status,
                crate::networking::contacts::Event::Direct(event) => {
                    self.direct_chat.handle(event, &self.settings);
                }
            }
        }
        if self
            .call
            .incoming_call
            .as_ref()
            .is_some_and(|call| Instant::now() >= call.expires)
        {
            let _ = self.answer_call(CallOutcome::Expired);
        }
        for (target, signal) in self.call.outgoing_calls.expire(Instant::now()) {
            let _ = self.send_call_outcome(&target, Some(signal.call_id), signal.outcome);
        }
        if self
            .call
            .pending_friend_call
            .as_ref()
            .is_some_and(|friend| {
                !self
                    .call
                    .outgoing_calls
                    .active(&CallTarget::Contact(friend.clone()))
            })
        {
            self.call.pending_friend_call = None;
            self.call.pending_voice_channel = None;
        }
        if self.call.incoming_call.is_some()
            && self.call.ring_tick.elapsed() > Duration::from_secs(3)
        {
            if self.settings.notification_sounds.ringtone
                && self.settings.profile_presence.mode.allows_ringtone()
                && self.settings.notification_sounds.volume_percent > 0
                && self.ensure_audio_output().is_ok()
                && let Some(audio) = &self.call.audio
            {
                audio.ringtone(self.settings.notification_sounds.volume_percent);
            }
            self.call.ring_tick = Instant::now();
        }
    }
}
