//! Friend lookups and filtering. Normalize names once per contact snapshot.
use super::{ContactId, Friend, FriendFilter, HashMap, Mode, Panel, ProfilePresence, library};
use campfire_application::contacts::RoomParticipant;

#[derive(Default)]
pub(super) struct FriendDirectory {
    sorted: Vec<(String, Friend)>,
    by_contact: HashMap<ContactId, usize>,
    by_peer: HashMap<String, usize>,
}

impl FriendDirectory {
    pub(super) fn new(friends: Vec<Friend>) -> Self {
        let mut sorted: Vec<_> = friends
            .into_iter()
            .map(|friend| (friend.name.to_lowercase(), friend))
            .collect();
        sorted.sort_unstable_by(|(left, a), (right, b)| {
            left.cmp(right).then_with(|| a.id.cmp(&b.id))
        });
        let mut by_contact = HashMap::with_capacity(sorted.len());
        let mut by_peer = HashMap::with_capacity(sorted.len());
        for (index, (_, friend)) in sorted.iter().enumerate() {
            by_contact.insert(friend.id, index);
            by_peer.insert(friend.room_peer.clone(), index);
        }
        Self {
            sorted,
            by_contact,
            by_peer,
        }
    }

    pub(super) fn get(&self, contact: &ContactId) -> Option<&Friend> {
        self.by_contact
            .get(contact)
            .map(|&index| &self.sorted[index].1)
    }

    pub(super) fn by_peer(&self, peer: &str) -> Option<&Friend> {
        self.by_peer.get(peer).map(|&index| &self.sorted[index].1)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &Friend> {
        self.sorted.iter().map(|(_, friend)| friend)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.sorted.is_empty()
    }
}

type VisibleFriend<'a> = (&'a Friend, Option<&'a ProfilePresence>);

impl Panel {
    // All call buttons follow the same visibility rules. A room can supply
    // presence before a contact route is ready, but cannot undo invisibility.
    fn displayed_presence<'a>(
        &'a self,
        friend: &Friend,
        room_presence: Option<&'a ProfilePresence>,
    ) -> Option<&'a ProfilePresence> {
        let direct = self.presence.get(&friend.id);
        if direct.is_some_and(|profile| profile.mode == Mode::Invisible) {
            return None;
        }
        if self.is_online(&friend.id) {
            direct
        } else {
            room_presence.filter(|profile| profile.mode != Mode::Invisible)
        }
    }

    pub(super) fn friend_available(&self, friend: &Friend, members: &[RoomParticipant]) -> bool {
        let room_presence = members
            .iter()
            .find(|member| !member.local && member.id == friend.room_peer)
            .map(|member| &member.presence);
        self.displayed_presence(friend, room_presence).is_some()
    }

    pub(super) fn visible_friends<'a>(
        &'a self,
        members: &'a [RoomParticipant],
        preferences: &library::Preferences,
    ) -> impl Iterator<Item = VisibleFriend<'a>> {
        let members: HashMap<_, _> = members
            .iter()
            .filter(|member| !member.local)
            .map(|member| (member.id.as_str(), &member.presence))
            .collect();
        let search = self.search.trim().to_lowercase();
        let mut online_favorites = Vec::new();
        let mut online = Vec::new();
        let mut offline_favorites = Vec::new();
        let mut offline = Vec::new();
        for (name, friend) in &self.friends.sorted {
            if !search.is_empty() && !name.contains(&search) {
                continue;
            }
            let favorite = preferences.favorite_friends.contains(&friend.id);
            if preferences.friend_filter == FriendFilter::Favorites && !favorite {
                continue;
            }
            let presence =
                self.displayed_presence(friend, members.get(friend.room_peer.as_str()).copied());
            if preferences.friend_filter == FriendFilter::Online && presence.is_none() {
                continue;
            }
            let group = match (presence.is_some(), favorite) {
                (true, true) => &mut online_favorites,
                (true, false) => &mut online,
                (false, true) => &mut offline_favorites,
                (false, false) => &mut offline,
            };
            group.push((friend, presence));
        }
        online_favorites
            .into_iter()
            .chain(online)
            .chain(offline_favorites)
            .chain(offline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::contacts::Event;

    #[test]
    fn search_presence_and_call_actions_share_the_same_friend_snapshot() {
        let mut panel = Panel::default();
        let friend = |id: u8, name: &str| Friend {
            id: [id; 32],
            name: name.into(),
            avatar: None,
            room_peer: id.to_string(),
        };
        panel.apply(Event::Friends(vec![
            friend(3, "Аня"),
            friend(2, "аНЯ"),
            friend(4, "Иван"),
            friend(1, "Олег"),
        ]));
        let member = |id: u8| RoomParticipant {
            id: id.to_string(),
            name: "Участник".into(),
            local: false,
            sharing: false,
            can_add_friend: false,
            contact: Some([id; 32]),
            ring_allowed: true,
            advertises_avatar: false,
            avatar: None,
            presence: ProfilePresence::default(),
            voice_channel: None,
            voice_activity: campfire_application::voice::PeerActivity {
                speaking: false,
                muted: false,
                deafened: false,
                gain_percent: 100,
            },
        };
        let members = [member(4), member(3)];
        panel.apply(Event::Online {
            contact: [1; 32],
            online: true,
            presence: ProfilePresence::default(),
        });
        panel.apply(Event::Online {
            contact: [3; 32],
            online: false,
            presence: ProfilePresence {
                mode: Mode::Invisible,
                ..Default::default()
            },
        });
        let mut preferences = library::Preferences::default();
        preferences.favorite_friends.extend([[4; 32], [2; 32]]);
        let list = |panel: &Panel, preferences: &library::Preferences| {
            panel
                .visible_friends(&members, preferences)
                .map(|(friend, presence)| {
                    assert_eq!(presence.is_some(), panel.friend_available(friend, &members));
                    friend.id[0]
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(list(&panel, &preferences), [4, 1, 2, 3]);
        preferences.friend_filter = FriendFilter::Online;
        assert_eq!(list(&panel, &preferences), [4, 1]);
        preferences.friend_filter = FriendFilter::Favorites;
        assert_eq!(list(&panel, &preferences), [4, 2]);
        preferences.friend_filter = FriendFilter::All;
        preferences.favorite_friends.clear();
        panel.search = "  АНя ".into();
        assert_eq!(list(&panel, &preferences), [2, 3]);
        panel.apply(Event::Friends(vec![friend(3, "Аня")]));
        assert_eq!(list(&panel, &preferences), [3]);
        assert!(panel.friend_by_peer("4").is_none());
        assert!(!panel.is_online(&[1; 32]));
    }
}
