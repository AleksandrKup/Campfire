use super::Tile;
use crate::networking::room::Member;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A screen share and its owner's voice tile have separate positions.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum TileKey {
    Stream(String),
    Person(String),
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CallLayout {
    order: Vec<TileKey>,
    pinned: HashSet<TileKey>,
}

impl CallLayout {
    pub(super) fn is_pinned(&self, key: &TileKey) -> bool {
        self.pinned.contains(key)
    }

    pub(super) fn arrange<T>(&self, tiles: &mut [T], key: impl Fn(&T) -> TileKey) {
        tiles.sort_by_key(|tile| {
            let key = key(tile);
            (
                !self.is_pinned(&key),
                self.order
                    .iter()
                    .position(|saved| saved == &key)
                    .unwrap_or(usize::MAX),
            )
        });
    }

    pub(super) fn toggle_pin(&mut self, key: TileKey, visible: &[TileKey]) {
        self.remember(visible);
        if !self.pinned.remove(&key) {
            self.pinned.insert(key);
        }
    }

    /// Swap visible neighbours within a pin group, preserving hidden tiles.
    pub(super) fn move_relative(
        &mut self,
        key: &TileKey,
        neighbour: &TileKey,
        visible: &[TileKey],
    ) -> bool {
        if key == neighbour || self.is_pinned(key) != self.is_pinned(neighbour) {
            return false;
        }
        if !visible.contains(key) || !visible.contains(neighbour) {
            return false;
        }
        self.remember(visible);
        let position = self.order.iter().position(|saved| saved == key).unwrap();
        let neighbour_position = self
            .order
            .iter()
            .position(|saved| saved == neighbour)
            .unwrap();
        self.order.swap(position, neighbour_position);
        true
    }

    fn remember(&mut self, visible: &[TileKey]) {
        for key in visible {
            if !self.order.contains(key) {
                self.order.push(key.clone());
            }
        }
    }
}

pub(super) fn collect_call_tiles(
    members: &[Member],
    own_id: &str,
    own_stream_visible: bool,
    only_streams: bool,
    channel: crate::voice_channels::VoiceChannel,
) -> Vec<Tile> {
    let mut tiles = Vec::new();
    for member in members {
        let visible = if member.address.id.to_string() == own_id {
            own_stream_visible
        } else {
            member.presence.sharing
        };
        if visible {
            tiles.push(Tile::Stream(member.clone()));
        }
    }
    if !only_streams {
        tiles.extend(
            members
                .iter()
                .filter(|member| member.presence.is_in_voice_channel(channel))
                .cloned()
                .map(Tile::Person),
        );
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::super::Settings;
    use super::*;
    use crate::networking::room::Presence;

    fn person(name: &str) -> TileKey {
        TileKey::Person(name.into())
    }

    #[test]
    fn layout_survives_storage_and_reconnection_in_a_different_member_order() {
        let original = vec![
            TileKey::Stream("friend".into()),
            person("friend"),
            person("other"),
        ];
        let mut layout = CallLayout::default();
        layout.toggle_pin(original[1].clone(), &original);
        assert!(layout.move_relative(&original[2], &original[0], &original));
        let restored: CallLayout =
            serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
        let mut reconnected = vec![
            person("other"),
            person("friend"),
            TileKey::Stream("friend".into()),
            person("new"),
        ];
        restored.arrange(&mut reconnected, Clone::clone);
        assert_eq!(
            reconnected,
            vec![
                person("friend"),
                person("other"),
                TileKey::Stream("friend".into()),
                person("new")
            ]
        );
    }

    #[test]
    fn hidden_tiles_keep_their_position_and_pin_groups_cannot_be_crossed() {
        let all = vec![person("first"), person("hidden"), person("last")];
        let mut layout = CallLayout::default();
        layout.remember(&all);
        assert!(layout.move_relative(&all[2], &all[0], &[all[0].clone(), all[2].clone()]));
        let mut visible_again = all.clone();
        layout.arrange(&mut visible_again, Clone::clone);
        assert_eq!(
            visible_again,
            vec![person("last"), person("hidden"), person("first")]
        );
        layout.toggle_pin(all[2].clone(), &all);
        assert!(!layout.move_relative(&all[0], &all[2], &all));
        assert!(!layout.move_relative(&all[0], &person("absent"), &all));
    }

    #[test]
    fn hiding_the_local_stream_keeps_other_streams_and_voice_tiles() {
        let members = [1, 2].map(|index| Member {
            structured_calls: true,
            name: format!("Участник {index}"),
            address: iroh::EndpointAddr::new(iroh::SecretKey::from_bytes(&[index; 32]).public()),
            presence: Presence {
                voice: true,
                voice_channel: Some(crate::voice_channels::VoiceChannel::General),
                sharing: true,
                ..Default::default()
            },
            contact: None,
        });
        let own_id = members[0].address.id.to_string();
        let remote_id = members[1].address.id.to_string();
        let keys = |own_stream_visible, only_streams| {
            collect_call_tiles(
                &members,
                &own_id,
                own_stream_visible,
                only_streams,
                crate::voice_channels::VoiceChannel::General,
            )
            .iter()
            .map(Tile::key)
            .collect::<Vec<_>>()
        };
        assert_eq!(
            keys(false, false),
            vec![
                TileKey::Stream(remote_id.clone()),
                TileKey::Person(own_id.clone()),
                TileKey::Person(remote_id.clone()),
            ]
        );
        assert_eq!(keys(false, true), vec![TileKey::Stream(remote_id.clone())]);
        assert_eq!(
            keys(true, true),
            vec![TileKey::Stream(own_id), TileKey::Stream(remote_id)]
        );
    }

    #[test]
    fn existing_settings_show_the_local_stream_and_a_hidden_stream_stays_hidden() {
        let mut settings: Settings = serde_json::from_str(r#"{"name":"Друг"}"#).unwrap();
        assert!(!settings.hide_own_stream);
        settings.hide_own_stream = true;
        let restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert!(restored.hide_own_stream);
    }

    #[test]
    fn voice_tiles_follow_the_selected_channel_while_room_streams_stay_visible() {
        use crate::voice_channels::VoiceChannel;
        let members: Vec<_> = VoiceChannel::ALL
            .into_iter()
            .enumerate()
            .map(|(index, channel)| Member {
                structured_calls: true,
                name: format!("Friend {index}"),
                address: iroh::EndpointAddr::new(
                    iroh::SecretKey::from_bytes(&[index as u8 + 1; 32]).public(),
                ),
                presence: Presence {
                    voice: true,
                    voice_channel: Some(channel),
                    sharing: true,
                    ..Default::default()
                },
                contact: None,
            })
            .collect();
        let own_id = members[0].address.id.to_string();
        let selected_id = members[1].address.id.to_string();
        let keys: Vec<_> = collect_call_tiles(&members, &own_id, true, false, VoiceChannel::Games)
            .iter()
            .map(Tile::key)
            .collect();
        assert_eq!(keys.len(), 4);
        assert!(keys.contains(&TileKey::Person(selected_id)));
        assert!(!keys.contains(&TileKey::Person(own_id)));
        assert_eq!(
            keys.iter()
                .filter(|key| matches!(key, TileKey::Stream(_)))
                .count(),
            3
        );
    }
}
