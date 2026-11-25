use super::Campfire;
use crate::call_states::{CallOutcome, CallTarget};
use crate::localization::tr;
use crate::networking::contacts::{AdvertisedContact, Command as ContactCommand, Friend};
use std::time::{Duration, Instant};

fn publish_pending_friends(
    dirty: &mut bool,
    friends: &[Friend],
    commands: &tokio::sync::mpsc::Sender<ContactCommand>,
) {
    if *dirty && let Ok(slot) = commands.try_reserve() {
        slot.send(ContactCommand::Friends(friends.to_vec()));
        *dirty = false;
    }
}

impl Campfire {
    pub(super) fn refresh_contact_routes_from_room(
        &mut self,
        members: &[crate::networking::room::Member],
    ) {
        if refresh_contact_routes(&mut self.settings.friends, members) {
            self.contact_list_dirty = true;
            self.save_settings();
        }
    }

    pub(super) fn own_contact(
        &self,
        token: String,
    ) -> anyhow::Result<crate::networking::contacts::Friend> {
        Ok(crate::networking::contacts::Friend {
            name: self.settings.name.clone(),
            address: self
                .contact_address
                .clone()
                .ok_or_else(|| anyhow::anyhow!(tr!(friends_list_is_still_connecting)))?,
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

    pub(super) fn poll_contacts(&mut self, context: &eframe::egui::Context) {
        self.friend_avatars.poll_restored();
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
        publish_pending_friends(
            &mut self.contact_list_dirty,
            &self.settings.friends,
            &self.contacts.commands,
        );
        let mut remaining_events = 24;
        let deadline = Instant::now() + Duration::from_millis(4);
        while remaining_events > 0
            && Instant::now() < deadline
            && let Ok(event) = self.contacts.events.try_recv()
        {
            remaining_events -= 1;
            match event {
                crate::networking::contacts::Event::Ready(address) => {
                    self.contact_address = Some(address.clone());
                    if let Some(handle) = &self.room.handle {
                        handle.publish_contact(address);
                    }
                }
                crate::networking::contacts::Event::Online {
                    id,
                    online,
                    advertised,
                    presence,
                } => {
                    if !self.settings.accepts_contact(&id) {
                        continue;
                    }
                    self.friend_online
                        .insert(id.clone(), presence.visible_to_friends(online));
                    if let Some(profile) = advertised.as_ref() {
                        self.friend_avatars
                            .observe(&id, profile.avatar_digest, |digest| {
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
                    if let Some(advertised) = advertised
                        && apply_friend_profile(&mut self.settings.friends, advertised)
                    {
                        self.contact_list_dirty = true;
                        self.save_settings();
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
        if remaining_events == 0 || Instant::now() >= deadline {
            context.request_repaint_of(eframe::egui::ViewportId::ROOT);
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

fn refresh_contact_routes(
    friends: &mut [Friend],
    members: &[crate::networking::room::Member],
) -> bool {
    let mut changed = false;
    for friend in friends {
        let Some(member) = members.iter().find(|member| {
            member.address.id.to_string() == friend.room_peer
                && member
                    .contact
                    .as_ref()
                    .is_some_and(|contact| contact.id == friend.address.id)
        }) else {
            continue;
        };
        // The room connection authenticates the saved room key. Only that peer
        // can refresh the route of the saved contact.
        let direct = member
            .address
            .ip_addrs()
            .copied()
            .map(iroh::TransportAddr::Ip);
        let refreshed = iroh::EndpointAddr::from_parts(friend.address.id, direct);
        if !refreshed.addrs.is_empty() && refreshed != friend.address {
            friend.address = refreshed;
            changed = true;
        }
    }
    changed
}

fn apply_friend_profile(friends: &mut [Friend], advertised: AdvertisedContact) -> bool {
    let Some(friend) = friends
        .iter_mut()
        .find(|friend| friend.address.id == advertised.address.id)
    else {
        return false;
    };
    let name: String = advertised.name.chars().take(40).collect();
    if friend.name == name && friend.address == advertised.address {
        return false;
    }
    friend.name = name;
    friend.address = advertised.address;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_friend_learns_the_shared_port_only_from_the_paired_room_key() {
        let contact = iroh::SecretKey::generate().public();
        let room = iroh::SecretKey::generate().public();
        let old_address =
            iroh::EndpointAddr::new(contact).with_ip_addr(([127, 0, 0, 1], 41000).into());
        let shared_socket = ([127, 0, 0, 1], 42000).into();
        let mut friend = Friend {
            name: "Сохранённый друг".into(),
            address: old_address.clone(),
            room_peer: room.to_string(),
            token: "existing-friendship".into(),
        };
        let mut member = crate::networking::room::Member {
            structured_calls: true,
            name: friend.name.clone(),
            address: iroh::EndpointAddr::new(iroh::SecretKey::generate().public())
                .with_ip_addr(shared_socket),
            presence: Default::default(),
            contact: Some(old_address.clone()),
        };
        let friends = std::slice::from_mut(&mut friend);
        assert!(!refresh_contact_routes(
            friends,
            std::slice::from_ref(&member)
        ));
        assert_eq!(friends[0].address, old_address);
        member.address = iroh::EndpointAddr::new(room).with_ip_addr(shared_socket);
        assert!(refresh_contact_routes(
            friends,
            std::slice::from_ref(&member)
        ));
        assert_eq!(friends[0].address.id, contact);
        assert_eq!(
            friends[0].address.ip_addrs().copied().collect::<Vec<_>>(),
            vec![shared_socket]
        );
        assert_eq!(friends[0].token, "existing-friendship");
        assert!(!refresh_contact_routes(friends, &[member]));
    }
    #[test]
    fn pending_friend_routes_deliver_the_latest_profile_when_the_queue_reopens() {
        let identity = iroh::SecretKey::generate().public();
        let mut friends = vec![Friend {
            name: "Старое имя".into(),
            address: identity.into(),
            room_peer: "synthetic".into(),
            token: "fixture".into(),
        }];
        let (commands, mut inbox) = tokio::sync::mpsc::channel(1);
        commands.try_send(ContactCommand::NetworkChanged).unwrap();
        let mut dirty = false;
        for port in [41001, 41002] {
            let advertised = AdvertisedContact {
                name: format!("Друг {port}"),
                address: iroh::EndpointAddr::new(identity)
                    .with_ip_addr(([127, 0, 0, 1], port).into()),
                avatar_digest: None,
            };
            dirty |= apply_friend_profile(&mut friends, advertised);
            publish_pending_friends(&mut dirty, &friends, &commands);
            assert!(dirty);
        }
        assert!(matches!(
            inbox.try_recv(),
            Ok(ContactCommand::NetworkChanged)
        ));
        publish_pending_friends(&mut dirty, &friends, &commands);
        let Ok(ContactCommand::Friends(delivered)) = inbox.try_recv() else {
            panic!("Missing friend list")
        };
        assert_eq!(delivered[0].name, "Друг 41002");
        assert_eq!(delivered[0].address, friends[0].address);
        assert_eq!(delivered[0].token, "fixture");
        assert!(!dirty);
    }
}
