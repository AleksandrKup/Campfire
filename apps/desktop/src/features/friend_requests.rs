use crate::contacts::Friend;
use crate::{clock::timestamp, identifiers::random_id};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RequestState {
    Incoming,
    Outgoing,
    Declined,
    Cancelled,
    Accepted,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct FriendRequest {
    pub(crate) id: String,
    pub(crate) room_id: String,
    pub(crate) profile: Friend,
    pub(crate) state: RequestState,
    pub(crate) created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) established_token: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct FriendRequests(pub(crate) Vec<FriendRequest>);

pub(crate) fn established_retry_token(
    friends: &[Friend],
    identity: campfire_networking::identity::EndpointId,
    peer: &str,
) -> Option<String> {
    friends
        .iter()
        .find(|friend| friend.address.id == identity && friend.room_peer == peer)
        .map(|friend| friend.token.clone())
}

impl FriendRequests {
    pub(crate) fn mark_accepted(&mut self, id: &str, token: String) {
        if let Some(request) = self.0.iter_mut().find(|request| request.id == id) {
            request.state = RequestState::Accepted;
            request.established_token = Some(token);
        }
    }

    pub(crate) fn cancelled_establishment(
        &self,
        room_id: &str,
        peer: &str,
        token: &str,
        friends: &[Friend],
    ) -> Option<campfire_networking::identity::EndpointId> {
        self.matching(room_id, peer, token, RequestState::Accepted)
            .filter(|request| {
                friends.iter().any(|friend| {
                    friend.address.id == request.profile.address.id
                        && Some(&friend.token) == request.established_token.as_ref()
                })
            })
            .map(|request| request.profile.address.id)
    }
    pub(crate) fn get(&self, id: &str) -> Option<&FriendRequest> {
        self.0.iter().find(|request| request.id == id)
    }

    pub(crate) fn record(
        &mut self,
        room_id: &str,
        profile: Friend,
        state: RequestState,
    ) -> (String, bool) {
        if let Some(existing) = self.0.iter_mut().find(|request| {
            request.room_id == room_id
                && request.profile.address.id == profile.address.id
                && request.profile.room_peer == profile.room_peer
                && (request.profile.token == profile.token || request.state == state)
                && match state {
                    RequestState::Incoming => matches!(
                        request.state,
                        RequestState::Incoming | RequestState::Declined
                    ),
                    RequestState::Outgoing => matches!(
                        request.state,
                        RequestState::Outgoing | RequestState::Cancelled
                    ),
                    _ => request.state == state,
                }
        }) {
            // A repeated delivery never replaces a recorded rejection or its nonce.
            let changed = existing.state == state
                && (existing.profile.token != profile.token
                    || existing.profile.name != profile.name
                    || existing.profile.address != profile.address
                    || existing.profile.room_peer != profile.room_peer);
            if existing.state == state {
                existing.profile = profile;
            }
            return (existing.id.clone(), changed);
        }
        if state == RequestState::Incoming {
            // A fresh request supersedes older undecided/rejected requests from this
            // authenticated room key, even if it announces a different contact key.
            self.0.retain(|request| {
                !(request.room_id == room_id
                    && request.profile.room_peer == profile.room_peer
                    && matches!(
                        request.state,
                        RequestState::Incoming | RequestState::Declined
                    ))
            });
        }
        let id = random_id();
        self.0.push(FriendRequest {
            id: id.clone(),
            room_id: room_id.into(),
            profile,
            state,
            created_at: timestamp(),
            established_token: None,
        });
        (id, true)
    }

    pub(crate) fn matching(
        &self,
        room_id: &str,
        peer: &str,
        token: &str,
        state: RequestState,
    ) -> Option<&FriendRequest> {
        self.0.iter().find(|request| {
            request.room_id == room_id
                && request.profile.room_peer == peer
                && request.profile.token == token
                && request.state == state
        })
    }

    pub(crate) fn remove_matching(
        &mut self,
        room_id: &str,
        peer: &str,
        token: &str,
        states: &[RequestState],
    ) -> bool {
        let before = self.0.len();
        self.0.retain(|request| {
            !(request.room_id == room_id
                && request.profile.room_peer == peer
                && request.profile.token == token
                && states.contains(&request.state))
        });
        before != self.0.len()
    }

    pub(crate) fn accepted_token(&self, incoming: &FriendRequest) -> String {
        self.0
            .iter()
            .filter(|request| {
                request.room_id == incoming.room_id
                    && request.profile.address.id == incoming.profile.address.id
                    && request.profile.room_peer == incoming.profile.room_peer
                    && request.state == RequestState::Outgoing
            })
            .map(|request| request.profile.token.as_str())
            .chain([incoming.profile.token.as_str()])
            .min()
            .unwrap_or(&incoming.profile.token)
            .to_owned()
    }

    pub(crate) fn finish_contact(&mut self, identity: campfire_networking::identity::EndpointId) {
        self.0.retain(|request| {
            request.profile.address.id != identity
                || !matches!(
                    request.state,
                    RequestState::Incoming | RequestState::Outgoing
                )
        });
    }

    pub(crate) fn revoke_contact(&mut self, identity: campfire_networking::identity::EndpointId) {
        for request in &mut self.0 {
            if request.profile.address.id == identity {
                request.state = match request.state {
                    RequestState::Incoming => RequestState::Declined,
                    RequestState::Outgoing => RequestState::Cancelled,
                    RequestState::Accepted => RequestState::Declined,
                    state => state,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile(identity: campfire_networking::identity::EndpointId, token: char) -> Friend {
        Friend {
            name: "Друг".into(),
            address: identity.into(),
            room_peer: identity.to_string(),
            token: token.to_string().repeat(43),
        }
    }

    #[test]
    fn different_room_keys_cannot_replace_a_request_or_supply_its_shared_token() {
        let identity = campfire_networking::identity::SecretKey::generate().public();
        let mut honest = profile(identity, 'z');
        honest.room_peer = "honest-room-key".into();
        honest.name = "Настоящий отправитель".into();
        let mut impostor = honest.clone();
        impostor.room_peer = "different-room-key".into();
        impostor.name = "Другой отправитель".into();
        let mut requests = FriendRequests::default();
        let (honest_id, _) = requests.record("room", honest.clone(), RequestState::Incoming);
        let (impostor_id, _) = requests.record("room", impostor.clone(), RequestState::Incoming);
        assert_ne!(honest_id, impostor_id);
        assert_eq!(
            requests.get(&honest_id).unwrap().profile.room_peer,
            honest.room_peer
        );
        assert_eq!(requests.get(&honest_id).unwrap().profile.name, honest.name);
        impostor.token = "a".repeat(43);
        requests.record("room", impostor, RequestState::Outgoing);
        assert_eq!(
            requests.accepted_token(requests.get(&honest_id).unwrap()),
            "z".repeat(43)
        );
        honest.token = "y".repeat(43);
        requests.record("room", honest, RequestState::Outgoing);
        let mut restored: FriendRequests =
            serde_json::from_str(&serde_json::to_string(&requests).unwrap()).unwrap();
        assert_eq!(
            restored.accepted_token(restored.get(&honest_id).unwrap()),
            "y".repeat(43)
        );
        assert!(!restored.remove_matching(
            "room",
            "different-room-key",
            &"z".repeat(43),
            &[RequestState::Outgoing]
        ));
        assert!(restored.get(&honest_id).is_some());
        assert!(restored.get(&impostor_id).is_some());
    }

    #[test]
    fn saved_requests_keep_decisions_and_ignore_old_nonces_and_other_rooms() {
        let identity = campfire_networking::identity::SecretKey::generate().public();
        let mut requests = FriendRequests::default();
        let (incoming, _) =
            requests.record("room-a", profile(identity, 'a'), RequestState::Incoming);
        requests
            .0
            .iter_mut()
            .find(|request| request.id == incoming)
            .unwrap()
            .state = RequestState::Declined;
        requests.record("room-a", profile(identity, 'a'), RequestState::Incoming);
        assert_eq!(
            requests.get(&incoming).unwrap().state,
            RequestState::Declined
        );
        let (newer, _) = requests.record("room-a", profile(identity, 'b'), RequestState::Incoming);
        let (other_room, _) =
            requests.record("room-b", profile(identity, 'b'), RequestState::Incoming);
        let json = serde_json::to_string(&requests).unwrap();
        let mut restored: FriendRequests = serde_json::from_str(&json).unwrap();
        assert!(!restored.remove_matching(
            "room-a",
            &identity.to_string(),
            &"a".repeat(43),
            &[RequestState::Incoming]
        ));
        assert!(restored.get(&newer).is_some());
        restored.remove_matching(
            "room-a",
            &identity.to_string(),
            &"b".repeat(43),
            &[RequestState::Incoming],
        );
        assert!(restored.get(&newer).is_none());
        assert!(restored.get(&other_room).is_some());
        assert!(
            restored.get(&incoming).is_none(),
            "A new request supersedes the previous rejection"
        );
        assert!(!restored.remove_matching(
            "room-a",
            &identity.to_string(),
            &"a".repeat(43),
            &[RequestState::Declined]
        ));
    }

    #[test]
    fn retry_never_discloses_a_contact_token_to_a_different_room_key() {
        let identity = campfire_networking::identity::SecretKey::generate().public();
        let friend = profile(identity, 'a');
        let peer = friend.room_peer.clone();
        assert_eq!(
            established_retry_token(std::slice::from_ref(&friend), identity, &peer),
            Some("a".repeat(43))
        );
        assert!(
            established_retry_token(std::slice::from_ref(&friend), identity, "impostor-room-key")
                .is_none()
        );
        assert!(
            established_retry_token(
                &[friend],
                campfire_networking::identity::SecretKey::generate().public(),
                &peer
            )
            .is_none()
        );
    }

    #[test]
    fn cancellation_can_revoke_only_its_unacknowledged_friendship() {
        let identity = campfire_networking::identity::SecretKey::generate().public();
        let peer = identity.to_string();
        let mut requests = FriendRequests::default();
        let (id, _) = requests.record("room", profile(identity, 'a'), RequestState::Incoming);
        requests.mark_accepted(&id, "b".repeat(43));
        requests.finish_contact(identity);
        let json = serde_json::to_string(&requests).unwrap();
        let mut requests: FriendRequests = serde_json::from_str(&json).unwrap();
        let friend = profile(identity, 'b');
        assert_eq!(
            requests.cancelled_establishment(
                "room",
                &peer,
                &"a".repeat(43),
                std::slice::from_ref(&friend)
            ),
            Some(identity)
        );
        assert!(
            requests
                .cancelled_establishment(
                    "different-room",
                    &peer,
                    &"a".repeat(43),
                    std::slice::from_ref(&friend)
                )
                .is_none()
        );
        assert!(
            requests
                .cancelled_establishment(
                    "room",
                    &peer,
                    &"c".repeat(43),
                    std::slice::from_ref(&friend)
                )
                .is_none()
        );
        assert!(
            requests
                .cancelled_establishment("room", &peer, &"a".repeat(43), &[profile(identity, 'c')])
                .is_none()
        );
        requests.remove_matching("room", &peer, &"a".repeat(43), &[RequestState::Accepted]);
        assert!(
            requests
                .cancelled_establishment("room", &peer, &"a".repeat(43), &[friend])
                .is_none(),
            "An old cancellation must not revoke an acknowledged friendship"
        );
    }

    #[test]
    fn simultaneous_requests_choose_the_same_token_and_cancellation_disables_acceptance() {
        let alice = campfire_networking::identity::SecretKey::generate().public();
        let bob = campfire_networking::identity::SecretKey::generate().public();
        let mut alice_requests = FriendRequests::default();
        let mut bob_requests = FriendRequests::default();
        let (outgoing, _) =
            alice_requests.record("room", profile(bob, 'a'), RequestState::Outgoing);
        let (incoming, _) =
            alice_requests.record("room", profile(bob, 'b'), RequestState::Incoming);
        bob_requests.record("room", profile(alice, 'b'), RequestState::Outgoing);
        let (bob_incoming, _) =
            bob_requests.record("room", profile(alice, 'a'), RequestState::Incoming);
        assert_eq!(
            alice_requests.accepted_token(alice_requests.get(&incoming).unwrap()),
            bob_requests.accepted_token(bob_requests.get(&bob_incoming).unwrap())
        );
        alice_requests.revoke_contact(bob);
        assert!(
            alice_requests
                .matching(
                    "room",
                    &bob.to_string(),
                    &"a".repeat(43),
                    RequestState::Outgoing
                )
                .is_none()
        );
        assert!(alice_requests.get(&outgoing).is_some());
        alice_requests.finish_contact(bob);
        assert!(
            alice_requests.get(&outgoing).is_some(),
            "Unacknowledged cancellation must survive"
        );
    }
}
