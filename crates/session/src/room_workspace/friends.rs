use super::{Controller, Session};
use crate::profile_settings::Settings;
use base64::Engine;
use campfire_application::{
    contacts::{self, Direction, Error, Event, ManagementRequest, RoomParticipant},
    room::RoomEvent,
    session::QueueUnavailable,
};
use campfire_infrastructure::storage::{JsonSaveOutcome, save_json_with_outcome};
use campfire_networking::identity::{EndpointAddr, EndpointId, TransportAddr};
use campfire_networking::{
    contact_model::Friend,
    contact_requests::{FriendRequest, RequestState, established_retry_token},
};
use campfire_networking::{
    contacts as actor,
    room::{Command, Member},
};
use std::time::{Duration, Instant};

const RETRY_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Updated {
    Nothing,
    Requests,
    Friends,
}

impl Controller {
    pub(super) fn send_profile_fingerprints(&self, peer: Option<String>) {
        use campfire_infrastructure::profile_fingerprint::public_key;
        let local = peer.as_ref().is_none_or(|peer| {
            self.room
                .as_ref()
                .is_some_and(|session| &session.own_id == peer)
        });
        let friend = peer.as_ref().and_then(|peer| {
            self.settings
                .friends
                .iter()
                .find(|friend| &friend.room_peer == peer)
        });
        let room = self
            .room
            .as_ref()
            .and_then(|session| {
                let id = peer.as_deref().unwrap_or(&session.own_id);
                session
                    .members
                    .iter()
                    .find(|member| member.address.id.to_string() == id)
                    .map(|member| public_key(member.address.id.as_bytes()))
            })
            .or_else(|| {
                friend
                    .and_then(|friend| friend.room_peer.parse::<EndpointId>().ok())
                    .map(|id| public_key(id.as_bytes()))
            });
        let contact = if local {
            self.contact_address
                .as_ref()
                .map(|address| public_key(address.id.as_bytes()))
        } else {
            friend.map(|friend| public_key(friend.address.id.as_bytes()))
        };
        self.output.send(RoomEvent::ProfileFingerprints(
            campfire_application::profile::fingerprints::Fingerprints {
                peer,
                room,
                contact,
            },
        ));
    }

    pub(super) fn manage_friend(&mut self, request: ManagementRequest) {
        let result = match request {
            ManagementRequest::Add { room_id, peer } => self.request_friend(&room_id, &peer),
            ManagementRequest::Accept(id) => self.accept_friend(&id),
            ManagementRequest::Decline(id) => {
                self.change_request(&id, RequestState::Incoming, RequestState::Declined)
            }
            ManagementRequest::Cancel(id) => {
                self.change_request(&id, RequestState::Outgoing, RequestState::Cancelled)
            }
            ManagementRequest::Remove(id) => self.remove_friend(id, false),
            ManagementRequest::Block(id) => self.remove_friend(id, true),
            ManagementRequest::Unblock(id) => EndpointId::from_bytes(&id)
                .map_err(|_| Error::ContactUnavailable)
                .and_then(|identity| self.unblock_friend(identity)),
        };
        self.contact_output.send(Event::Managed(result));
    }

    pub(super) fn send_management_snapshot(&self) {
        let requests = self
            .settings
            .friend_requests
            .0
            .iter()
            .filter_map(|request| {
                let direction = match request.state {
                    RequestState::Incoming => Direction::Incoming,
                    RequestState::Outgoing => Direction::Outgoing,
                    _ => return None,
                };
                Some(contacts::FriendRequest {
                    id: request.id.clone(),
                    name: request.profile.name.clone(),
                    room_id: request.room_id.clone(),
                    room_name: self
                        .settings
                        .rooms
                        .iter()
                        .find(|room| room.id == request.room_id)
                        .map(|room| room.name.clone()),
                    room_member_key: request.profile.room_peer.clone(),
                    contact_key: request.profile.address.id.to_string(),
                    direction,
                    in_original_room: self
                        .room
                        .as_ref()
                        .and_then(|session| session.room.as_ref())
                        .is_some_and(|room| room.id == request.room_id),
                    peer_available: self.contact_address.is_some()
                        && self
                            .room
                            .as_ref()
                            .is_some_and(|session| session.request_peer_available(request)),
                })
            })
            .collect();
        let mut blocked: Vec<_> = self
            .settings
            .blocked_contacts
            .iter()
            .filter_map(|(id, contact)| {
                let id = id.parse::<EndpointId>().ok()?;
                Some(contacts::Friend {
                    room_peer: String::new(),
                    avatar: None,
                    id: *id.as_bytes(),
                    name: contact.name.clone(),
                })
            })
            .collect();
        blocked.sort_unstable_by(|left, right| {
            left.name.cmp(&right.name).then(left.id.cmp(&right.id))
        });
        self.contact_output
            .send(Event::Management { requests, blocked });
    }

    pub(super) fn send_room_participants(&self) {
        let Some(session) = &self.room else { return };
        self.output.send(RoomEvent::Members(
            session
                .members
                .iter()
                .map(|member| {
                    let id = member.address.id.to_string();
                    let activity = member_activity(member);
                    let can_add_friend = id != session.own_id
                        && member.contact.as_ref().is_some_and(|address| {
                            self.can_request_friend(session, &id, address.id).is_ok()
                        });
                    RoomParticipant {
                        presence: member.presence.profile.in_shared_room(),
                        advertises_avatar: member.presence.avatar_digest().is_some(),
                        voice_channel: activity.channel,
                        voice_activity: campfire_application::voice::PeerActivity {
                            speaking: activity.speaking,
                            muted: activity.muted,
                            deafened: activity.deafened,
                            gain_percent: self
                                .settings
                                .voice_volumes
                                .get(&id)
                                .copied()
                                .unwrap_or(100)
                                .min(campfire_application::voice::MAX_PEER_GAIN_PERCENT),
                        },
                        local: id == session.own_id,
                        ring_allowed: !self.settings.blocks_room_peer(&id),
                        contact: self
                            .settings
                            .friends
                            .iter()
                            .find(|friend| {
                                friend.room_peer == id
                                    || member
                                        .contact
                                        .as_ref()
                                        .is_some_and(|address| address.id == friend.address.id)
                            })
                            .filter(|friend| {
                                self.settings
                                    .accepts_contact(&friend.address.id.to_string())
                            })
                            .map(|friend| *friend.address.id.as_bytes()),
                        sharing: activity.sharing,
                        avatar: if id == session.own_id {
                            self.local_avatar.clone()
                        } else {
                            session.avatars.get(member.address.id).cloned()
                        },
                        id,
                        name: member.name.clone(),
                        can_add_friend,
                    }
                })
                .collect(),
        ));
    }

    pub(super) fn update_friend_members(&mut self, members: Vec<Member>) {
        let Some(session) = &mut self.room else {
            return;
        };
        let sounds = self.settings.notification_sounds;
        if sounds.participant_activity
            && sounds.volume_percent > 0
            && self.settings.profile_presence.mode.allows_ringtone()
            && session.voice.state().channel.is_some()
            && let Some(sound) = crate::notification_sounds::voice_activity_sound(
                &session.members,
                &members,
                &session.own_id,
            )
        {
            session
                .voice
                .participant_sound(sound, sounds.volume_percent);
        }
        // Voice activity arrives in the same event. Only changes to room
        // routes or contact identities affect contact management.
        let routes_changed = !session
            .members
            .iter()
            .map(member_route)
            .eq(members.iter().map(member_route));
        let names_changed = !session
            .members
            .iter()
            .map(|member| &member.name)
            .eq(members.iter().map(|member| &member.name));
        let member_avatar = |member: &Member| (member.address.id, member.presence.avatar_digest());
        let avatars_changed = !session
            .members
            .iter()
            .map(member_avatar)
            .eq(members.iter().map(member_avatar));
        if avatars_changed {
            let own = session.own_id.parse::<EndpointId>().ok();
            session.avatars.update(
                members
                    .iter()
                    .filter(|member| Some(member.address.id) != own)
                    .filter_map(|member| {
                        Some((member.address.id, member.presence.avatar_digest()?))
                    }),
                Instant::now(),
            );
        }
        let profiles_changed = !session
            .members
            .iter()
            .map(|member| &member.presence.profile)
            .eq(members.iter().map(|member| &member.presence.profile));
        if !routes_changed && !names_changed && !avatars_changed && !profiles_changed {
            for (previous, current) in session.members.iter().zip(&members) {
                let activity = member_activity(current);
                if activity != member_activity(previous) {
                    self.output.send(RoomEvent::MemberActivity {
                        peer: current.address.id.to_string(),
                        activity,
                    });
                }
            }
            session.members = members;
            return;
        }
        session.members = members;
        if routes_changed {
            let adjusted: Vec<_> = self
                .settings
                .friends
                .iter()
                .filter_map(|friend| {
                    let address = session.refreshed_contact_address(friend)?;
                    (address != friend.address).then_some(address)
                })
                .collect();
            if !adjusted.is_empty()
                && self
                    .update_relationships(|settings| {
                        for address in adjusted {
                            if let Some(friend) = settings
                                .friends
                                .iter_mut()
                                .find(|friend| friend.address.id == address.id)
                            {
                                friend.address = address;
                            }
                        }
                        Updated::Friends
                    })
                    .is_ok()
            {
                // `update_relationships` already published the room rows.
                return;
            }
            if !self.settings.friend_requests.0.is_empty() {
                self.send_management_snapshot();
            }
        }
        self.send_room_participants();
    }

    pub(super) fn refresh_friend_profile(&mut self, profile: actor::AdvertisedContact) {
        let Some(index) = self
            .settings
            .friends
            .iter()
            .position(|friend| friend.address.id == profile.address.id)
        else {
            return;
        };
        let friend = &self.settings.friends[index];
        let removed = self.friend_avatars.observe_friend(
            profile.address.id,
            profile.avatar_digest,
            self.contacts.commands(),
        );
        let name = campfire_domain::profile::limit_display_name(profile.name);
        if removed {
            self.send_contacts_snapshot();
        }
        if friend.name == name && friend.address == profile.address {
            return;
        }
        let _ = self.update_relationships(|settings| {
            let friend = &mut settings.friends[index];
            friend.name = name;
            friend.address = profile.address;
            Updated::Friends
        });
    }

    pub(super) fn publish_pending_friends(&mut self) {
        if self.contact_list_pending {
            self.contact_list_pending = matches!(
                self.contacts.commands().try_send_with(&mut || {
                    actor::Command::Friends(self.settings.friends.clone())
                }),
                Err(QueueUnavailable::Full)
            );
        }
    }

    fn can_request_friend(
        &self,
        session: &Session,
        peer: &str,
        contact: EndpointId,
    ) -> Result<(), Error> {
        if is_blocked(&self.settings, peer, contact) {
            return Err(Error::Blocked);
        }
        if self
            .settings
            .friends
            .iter()
            .any(|friend| friend.address.id == contact)
        {
            return Err(Error::AlreadyFriend);
        }
        if self.settings.friend_requests.0.iter().any(|request| {
            request.state == RequestState::Outgoing
                && request.profile.room_peer == peer
                && session
                    .room
                    .as_ref()
                    .is_some_and(|room| room.id == request.room_id)
        }) {
            return Err(Error::RequestUnavailable);
        }
        Ok(())
    }

    fn request_friend(&mut self, room_id: &str, peer: &str) -> Result<(), Error> {
        let session = self
            .room
            .as_ref()
            .filter(|session| session.room.as_ref().is_some_and(|room| room.id == room_id))
            .ok_or(Error::NotInOriginalRoom)?;
        let room_key = peer
            .parse::<EndpointId>()
            .map_err(|_| Error::ContactUnavailable)?;
        let peer = room_key.to_string();
        let member = session
            .members
            .iter()
            .find(|member| member.address.id == room_key && peer != session.own_id)
            .ok_or(Error::ContactUnavailable)?;
        let address = member.contact.clone().ok_or(Error::ContactConnecting)?;
        self.can_request_friend(session, &peer, address.id)?;
        let profile = Friend {
            name: member.name.clone(),
            address,
            room_peer: peer,
            token: base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(rand::random::<[u8; 32]>()),
        };
        self.update_relationships(|settings| {
            let (_, changed) =
                settings
                    .friend_requests
                    .record(room_id, profile, RequestState::Outgoing);
            if changed {
                Updated::Requests
            } else {
                Updated::Nothing
            }
        })
    }

    fn accept_friend(&mut self, id: &str) -> Result<(), Error> {
        let request = self
            .settings
            .friend_requests
            .get(id)
            .filter(|request| request.state == RequestState::Incoming)
            .cloned()
            .ok_or(Error::RequestUnavailable)?;
        if self.contact_address.is_none()
            || !self
                .room
                .as_ref()
                .is_some_and(|session| session.request_peer_available(&request))
        {
            return Err(Error::NotInOriginalRoom);
        }
        if is_blocked(
            &self.settings,
            &request.profile.room_peer,
            request.profile.address.id,
        ) {
            return Err(Error::Blocked);
        }
        let token = self.settings.friend_requests.accepted_token(&request);
        let address = self
            .room
            .as_ref()
            .and_then(|session| session.refreshed_contact_address(&request.profile));
        self.update_relationships(|settings| {
            settings.friend_requests.mark_accepted(id, token.clone());
            let mut friend = request.profile;
            friend.token = token;
            if let Some(address) = address {
                friend.address = address;
            }
            store_friend(settings, friend);
            Updated::Friends
        })?;
        self.clear_delivery(id);
        Ok(())
    }

    fn change_request(
        &mut self,
        id: &str,
        old: RequestState,
        new: RequestState,
    ) -> Result<(), Error> {
        if !self
            .settings
            .friend_requests
            .get(id)
            .is_some_and(|request| request.state == old)
        {
            return Err(Error::RequestUnavailable);
        }
        self.update_relationships(|settings| {
            if let Some(request) = settings
                .friend_requests
                .0
                .iter_mut()
                .find(|request| request.id == id)
            {
                request.state = new;
            }
            Updated::Requests
        })?;
        self.clear_delivery(id);
        Ok(())
    }

    fn remove_friend(&mut self, id: contacts::ContactId, block: bool) -> Result<(), Error> {
        let identity = EndpointId::from_bytes(&id).map_err(|_| Error::ContactUnavailable)?;
        let key = identity.to_string();
        if !self.settings.accepts_contact(&key) {
            return Err(Error::ContactUnavailable);
        }
        self.update_relationships(|settings| {
            if settings.remove_contact(&key, block).is_some() {
                settings.friend_requests.revoke_contact(identity);
            }
            Updated::Friends
        })?;
        self.friend_avatars.remove(identity);
        if let Some(session) = &mut self.room {
            session.friend_deliveries.retain(|id, _| {
                !self
                    .settings
                    .friend_requests
                    .get(id)
                    .is_some_and(|request| request.profile.address.id == identity)
            });
        }
        Ok(())
    }

    fn unblock_friend(&mut self, identity: EndpointId) -> Result<(), Error> {
        let key = identity.to_string();
        if !self.settings.blocked_contacts.contains_key(&key) {
            return Err(Error::ContactUnavailable);
        }
        self.update_relationships(|settings| {
            settings.blocked_contacts.remove(&key);
            Updated::Requests
        })
    }

    pub(super) fn receive_friend_request(&mut self, peer: String, profile: Friend) {
        let Some(session) = &self.room else { return };
        let Some(room) = &session.room else { return };
        let blocked = is_blocked(&self.settings, &peer, profile.address.id);
        if !blocked
            && self
                .settings
                .friends
                .iter()
                .any(|friend| friend.address.id == profile.address.id)
        {
            // A room peer can announce a contact address without proving it
            // owns the key. Only the original room peer may receive this token.
            if let Some(token) =
                established_retry_token(&self.settings.friends, profile.address.id, &peer)
                && let Some(address) = &self.contact_address
            {
                let _ =
                    session
                        .connection
                        .commands()
                        .try_send_with(&mut || Command::FriendAccepted {
                            peer: peer.clone(),
                            request_token: profile.token.clone(),
                            profile: own_contact(&self.settings, session, address, token.clone()),
                        });
            }
            return;
        }
        let room_id = room.id.clone();
        // A replay of an identical request has no state to persist.
        if self
            .settings
            .friend_requests
            .matching(&room_id, &peer, &profile.token, RequestState::Declined)
            .is_some()
            || (!blocked
                && self
                    .settings
                    .friend_requests
                    .matching(&room_id, &peer, &profile.token, RequestState::Incoming)
                    .is_some_and(|request| {
                        request.profile.address == profile.address
                            && request.profile.name == profile.name
                    }))
        {
            return;
        }
        let _ = self.update_relationships(|settings| {
            let (id, changed) =
                settings
                    .friend_requests
                    .record(&room_id, profile, RequestState::Incoming);
            let mut changed = changed;
            if blocked
                && let Some(request) = settings
                    .friend_requests
                    .0
                    .iter_mut()
                    .find(|request| request.id == id && request.state == RequestState::Incoming)
            {
                request.state = RequestState::Declined;
                changed = true;
            }
            if changed {
                Updated::Requests
            } else {
                Updated::Nothing
            }
        });
    }

    pub(super) fn receive_friend_acceptance(
        &mut self,
        peer: &str,
        request_token: &str,
        mut profile: Friend,
    ) {
        let Some(room_id) = self
            .room
            .as_ref()
            .and_then(|session| session.room.as_ref())
            .map(|room| &room.id)
        else {
            return;
        };
        let identity = profile.address.id;
        if is_blocked(&self.settings, peer, identity) {
            return;
        }
        let established_token = profile.token.clone();
        let matches = self
            .settings
            .friend_requests
            .matching(room_id, peer, request_token, RequestState::Outgoing)
            .is_some_and(|request| request.profile.address.id == identity);
        if matches
            && let Some(address) = self
                .room
                .as_ref()
                .and_then(|session| session.refreshed_contact_address(&profile))
        {
            profile.address = address;
        }
        if matches
            && self
                .update_relationships(|settings| {
                    store_friend(settings, profile);
                    Updated::Friends
                })
                .is_err()
        {
            return;
        }
        if self.settings.friends.iter().any(|friend| {
            friend.address.id == identity
                && friend.room_peer == peer
                && friend.token == established_token
        }) {
            self.ack_friend_decision(peer, request_token);
        }
    }

    pub(super) fn receive_friend_decision(&mut self, peer: &str, token: &str, cancelled: bool) {
        let Some(room_id) = self
            .room
            .as_ref()
            .and_then(|session| session.room.as_ref())
            .map(|room| room.id.clone())
        else {
            return;
        };
        let states: &[RequestState] = if cancelled {
            &[
                RequestState::Incoming,
                RequestState::Declined,
                RequestState::Accepted,
            ]
        } else {
            &[RequestState::Outgoing]
        };
        if !states.iter().any(|state| {
            self.settings
                .friend_requests
                .matching(&room_id, peer, token, *state)
                .is_some()
        }) {
            self.ack_friend_decision(peer, token);
            return;
        }
        if self
            .update_relationships(|settings| {
                let revoke = cancelled
                    .then(|| {
                        settings.friend_requests.cancelled_establishment(
                            &room_id,
                            peer,
                            token,
                            &settings.friends,
                        )
                    })
                    .flatten();
                let removed = revoke.is_some_and(|identity| {
                    settings.remove_contact(&identity.to_string(), false);
                    settings.friend_requests.revoke_contact(identity);
                    true
                });
                settings
                    .friend_requests
                    .remove_matching(&room_id, peer, token, states);
                if removed {
                    Updated::Friends
                } else {
                    Updated::Requests
                }
            })
            .is_ok()
        {
            self.ack_friend_decision(peer, token);
        }
    }

    pub(super) fn receive_friend_ack(&mut self, peer: &str, token: &str) {
        let Some(room_id) = self
            .room
            .as_ref()
            .and_then(|session| session.room.as_ref())
            .map(|room| room.id.clone())
        else {
            return;
        };
        let states = [
            RequestState::Declined,
            RequestState::Cancelled,
            RequestState::Accepted,
        ];
        if states.iter().any(|state| {
            self.settings
                .friend_requests
                .matching(&room_id, peer, token, *state)
                .is_some()
        }) {
            let _ = self.update_relationships(|settings| {
                settings
                    .friend_requests
                    .remove_matching(&room_id, peer, token, &states);
                Updated::Requests
            });
        }
    }

    fn ack_friend_decision(&self, peer: &str, token: &str) {
        if let Some(session) = &self.room {
            let _ =
                session
                    .connection
                    .commands()
                    .try_send_with(&mut || Command::FriendDecisionAck {
                        peer: peer.to_owned(),
                        request_token: token.to_owned(),
                    });
        }
    }

    fn clear_delivery(&mut self, id: &str) {
        if let Some(session) = &mut self.room {
            session.friend_deliveries.remove(id);
        }
    }

    fn update_relationships(
        &mut self,
        operation: impl FnOnce(&mut Settings) -> Updated,
    ) -> Result<(), Error> {
        let requests = self.settings.friend_requests.clone();
        let friends = self.settings.friends.clone();
        let favorites = self.settings.favorite_friends.clone();
        let blocked = self.settings.blocked_contacts.clone();
        let update = operation(&mut self.settings);
        if update == Updated::Nothing {
            return Ok(());
        }
        match save_json_with_outcome(&self.paths.settings.join("settings.json"), &self.settings) {
            Ok(JsonSaveOutcome::Saved) => {}
            Ok(JsonSaveOutcome::BackupRefreshFailed(error)) => {
                eprintln!("friend settings backup: {error:#}")
            }
            Err(error) => {
                self.settings.friend_requests = requests;
                self.settings.friends = friends;
                self.settings.favorite_friends = favorites;
                self.settings.blocked_contacts = blocked;
                eprintln!("friend settings: {error:#}");
                return Err(Error::Save);
            }
        }
        if update == Updated::Friends {
            self.contact_list_pending = true;
            self.send_contacts_snapshot();
        }
        self.send_management_snapshot();
        self.send_room_participants();
        Ok(())
    }

    pub(super) fn poll_friend_requests(&mut self) {
        let Some(session) = &mut self.room else {
            return;
        };
        let Some(address) = self.contact_address.as_ref() else {
            return;
        };
        session
            .friend_deliveries
            .retain(|id, _| self.settings.friend_requests.get(id).is_some());
        if self.settings.friend_requests.0.is_empty() {
            return;
        }
        let now = Instant::now();
        for request in &self.settings.friend_requests.0 {
            if request.state == RequestState::Incoming || !session.request_peer_available(request) {
                session.friend_deliveries.remove(&request.id);
                continue;
            }
            if session
                .friend_deliveries
                .get(&request.id)
                .is_some_and(|sent| now.duration_since(*sent) < RETRY_INTERVAL)
            {
                continue;
            }
            let commands = session.connection.commands();
            let peer = &request.profile.room_peer;
            let token = &request.profile.token;
            let sent = match request.state {
                RequestState::Outgoing => commands.try_send_with(&mut || Command::FriendRequest {
                    peer: peer.clone(),
                    profile: own_contact(&self.settings, session, address, token.clone()),
                }),
                RequestState::Declined => commands.try_send_with(&mut || Command::FriendDeclined {
                    peer: peer.clone(),
                    request_token: token.clone(),
                }),
                RequestState::Cancelled => {
                    commands.try_send_with(&mut || Command::FriendCancelled {
                        peer: peer.clone(),
                        request_token: token.clone(),
                    })
                }
                RequestState::Accepted => {
                    let Some(friend) = self.settings.friends.iter().find(|friend| {
                        friend.address.id == request.profile.address.id
                            && friend.room_peer == request.profile.room_peer
                            && Some(&friend.token) == request.established_token.as_ref()
                    }) else {
                        continue;
                    };
                    commands.try_send_with(&mut || Command::FriendAccepted {
                        peer: peer.clone(),
                        request_token: token.clone(),
                        profile: own_contact(
                            &self.settings,
                            session,
                            address,
                            friend.token.clone(),
                        ),
                    })
                }
                RequestState::Incoming => continue,
            };
            if sent.is_ok() {
                session.friend_deliveries.insert(request.id.clone(), now);
            }
        }
    }
}

impl Session {
    fn request_peer_available(&self, request: &FriendRequest) -> bool {
        self.room
            .as_ref()
            .is_some_and(|room| room.id == request.room_id)
            && request
                .profile
                .room_peer
                .parse::<EndpointId>()
                .is_ok_and(|peer| {
                    self.members.iter().any(|member| {
                        member.address.id == peer
                            && member
                                .contact
                                .as_ref()
                                .is_some_and(|address| address.id == request.profile.address.id)
                    })
                })
    }

    fn refreshed_contact_address(&self, friend: &Friend) -> Option<EndpointAddr> {
        let peer = friend.room_peer.parse::<EndpointId>().ok()?;
        let member = self.members.iter().find(|member| {
            member.address.id == peer
                && member
                    .contact
                    .as_ref()
                    .is_some_and(|contact| contact.id == friend.address.id)
        })?;
        // The room connection authenticates the saved room key. Refresh only
        // the route belonging to that same paired contact identity.
        let direct = member.address.ip_addrs().copied().map(TransportAddr::Ip);
        let address = EndpointAddr::from_parts(friend.address.id, direct);
        (!address.addrs.is_empty()).then_some(address)
    }
}

fn member_route(member: &Member) -> (&EndpointAddr, Option<EndpointId>) {
    (
        &member.address,
        member.contact.as_ref().map(|contact| contact.id),
    )
}

fn member_activity(member: &Member) -> campfire_application::contacts::ParticipantActivity {
    let presence = &member.presence;
    campfire_application::contacts::ParticipantActivity {
        channel: presence.voice_route().channel(),
        speaking: presence.voice && presence.speaking && !presence.muted && !presence.deafened,
        muted: presence.muted,
        deafened: presence.deafened,
        sharing: presence.sharing,
    }
}

fn is_blocked(settings: &Settings, room_peer: &str, contact: EndpointId) -> bool {
    !settings.blocked_contacts.is_empty()
        && (settings.blocked_contacts.contains_key(&contact.to_string())
            || settings.blocks_room_peer(room_peer))
}

fn own_contact(
    settings: &Settings,
    session: &Session,
    address: &EndpointAddr,
    token: String,
) -> Friend {
    Friend {
        name: settings.name.clone(),
        address: address.clone(),
        room_peer: session.own_id.clone(),
        token,
    }
}

fn store_friend(settings: &mut Settings, friend: Friend) {
    settings.friend_requests.finish_contact(friend.address.id);
    if let Some(saved) = settings
        .friends
        .iter_mut()
        .find(|saved| saved.address.id == friend.address.id)
    {
        *saved = friend;
    } else {
        settings.friends.push(friend);
    }
}
