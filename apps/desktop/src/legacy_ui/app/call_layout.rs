use super::Tile;
pub(super) use crate::call_layout::TileKey;
use crate::networking::room::Member;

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
