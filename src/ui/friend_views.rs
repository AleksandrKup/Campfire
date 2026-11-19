use crate::networking::contacts::Friend;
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
