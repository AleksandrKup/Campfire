use crate::{
    networking::{contacts::Friend, room::Member},
    profile_presence::{PresenceMode, ProfilePresence},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FriendFilter {
    Online,
    Favorites,
    #[default]
    #[serde(other)]
    All,
}

pub(crate) fn friends_visible_through_room(
    friends: &[Friend],
    contacts_online: &HashMap<String, bool>,
    contact_presences: &HashMap<String, ProfilePresence>,
    members: &[Member],
    own_room_id: &str,
) -> HashSet<String> {
    let peers: HashSet<_> = members
        .iter()
        .filter(|member| member.presence.profile.mode != PresenceMode::Invisible)
        .map(|member| member.address.id.to_string())
        .filter(|peer_id| peer_id != own_room_id)
        .collect();
    friends
        .iter()
        .filter(|friend| peers.contains(&friend.room_peer))
        .map(|friend| friend.address.id.to_string())
        .filter(|id| {
            contacts_online.get(id) != Some(&true)
                && contact_presences
                    .get(id)
                    .is_none_or(|presence| presence.mode != PresenceMode::Invisible)
        })
        .collect()
}

pub fn visible_friends(
    friends: &[Friend],
    online: &HashMap<String, bool>,
    favorites: &HashSet<String>,
    search: &str,
    filter: FriendFilter,
) -> Vec<Friend> {
    let search = search.trim().to_lowercase();
    let mut visible: Vec<_> = friends
        .iter()
        .filter(|friend| {
            let is_online = online.get(&friend.address.id.to_string()) == Some(&true);
            let is_favorite = favorites.contains(&friend.address.id.to_string());
            friend.name.to_lowercase().contains(&search)
                && match filter {
                    FriendFilter::All => true,
                    FriendFilter::Online => is_online,
                    FriendFilter::Favorites => is_favorite,
                }
        })
        .cloned()
        .collect();
    visible.sort_by_cached_key(|friend| {
        (
            online.get(&friend.address.id.to_string()) != Some(&true),
            !favorites.contains(&friend.address.id.to_string()),
            friend.name.to_lowercase(),
            friend.address.id.to_string(),
        )
    });
    visible
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_friend_present_in_the_room_is_visible_while_the_contact_service_is_offline() {
        let friend = Friend {
            name: "Друг".into(),
            address: iroh::EndpointAddr::new(iroh::SecretKey::generate().public()),
            room_peer: iroh::SecretKey::generate().public().to_string(),
            token: "x".repeat(43),
        };
        let member = Member {
            name: friend.name.clone(),
            address: iroh::EndpointAddr::new(friend.room_peer.parse().unwrap()),
            presence: Default::default(),
            structured_calls: false,
            contact: None,
        };
        let friend_id = friend.address.id.to_string();
        let online = HashMap::from([(friend_id.clone(), false)]);
        let room_only = |members: &[Member], presences, own_room_id| {
            friends_visible_through_room(
                std::slice::from_ref(&friend),
                &online,
                presences,
                members,
                own_room_id,
            )
        };
        let private = HashMap::from([(
            friend_id.clone(),
            ProfilePresence {
                mode: PresenceMode::Invisible,
                ..Default::default()
            },
        )]);
        let unknown = HashMap::new();
        let connected = std::slice::from_ref(&member);
        assert_eq!(
            room_only(connected, &unknown, ""),
            HashSet::from([friend_id.clone()])
        );
        assert!(room_only(&[], &unknown, "").is_empty());
        assert!(room_only(connected, &unknown, &friend.room_peer).is_empty());
        assert!(room_only(connected, &private, "").is_empty());
        let mut impostor = member;
        impostor.address = iroh::EndpointAddr::new(iroh::SecretKey::generate().public());
        impostor.contact = Some(friend.address.clone());
        assert!(room_only(&[impostor], &unknown, "").is_empty());
    }
    #[test]
    fn favorite_survives_room_key_update_for_same_contact() {
        let mut friend = Friend {
            name: "Friend".into(),
            address: iroh::EndpointAddr::new(iroh::SecretKey::generate().public()),
            room_peer: "old-room-key".into(),
            token: "x".repeat(43),
        };
        let favorites = HashSet::from([friend.address.id.to_string()]);
        friend.room_peer = "new-room-key".into();
        assert_eq!(
            visible_friends(
                &[friend],
                &HashMap::new(),
                &favorites,
                "",
                FriendFilter::Favorites
            )
            .len(),
            1
        );
    }
    #[test]
    fn search_filters_and_sorting_respect_independent_presence() {
        let friends: Vec<_> = ["Борис", "Анна", "Вера"]
            .into_iter()
            .map(|name| Friend {
                name: name.into(),
                address: iroh::EndpointAddr::new(iroh::SecretKey::generate().public()),
                room_peer: name.into(),
                token: "x".repeat(43),
            })
            .collect();
        let online = HashMap::from([(friends[1].address.id.to_string(), true)]);
        let favorites = HashSet::from([friends[0].address.id.to_string()]);
        let names = |search, filter| {
            visible_friends(&friends, &online, &favorites, search, filter)
                .into_iter()
                .map(|friend| friend.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("", FriendFilter::All), ["Анна", "Борис", "Вера"]);
        assert_eq!(names(" АННА ", FriendFilter::All), ["Анна"]);
        assert_eq!(names("", FriendFilter::Online), ["Анна"]);
        assert_eq!(names("", FriendFilter::Favorites), ["Борис"]);
        assert!(matches!(
            serde_json::from_str::<FriendFilter>("\"future-mode\"").unwrap(),
            FriendFilter::All
        ));
    }
}
