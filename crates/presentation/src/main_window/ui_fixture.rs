use super::{MainWindow, RoomParticipant};
use campfire_application::{
    contacts::{Event as ContactEvent, Friend},
    profile::status::{Mode, ProfilePresence},
    room::{RoomInfo, RoomWorkspace, VoiceChannel},
    session::SessionId,
    voice::PeerActivity,
};

pub(super) const CROWDED_ROOM_ID: &str = "ui-fixture-crowded-room";

/// Exercise the production layout with no users, capture or media devices.
pub(super) fn crowded_room<Workspace: RoomWorkspace, Exporter>(
    mut state: MainWindow<Workspace, Exporter>,
) -> MainWindow<Workspace, Exporter> {
    let session_id = SessionId::unique();
    state.room = Some(RoomInfo {
        id: CROWDED_ROOM_ID.to_owned(),
        session_id,
        can_manage_shared_pins: true,
        private_call: false,
        call_layout: Default::default(),
        selected_voice_channel: VoiceChannel::General,
        title: "Тестовая комната для проверки длинных названий".into(),
        invitation: None,
    });
    state.room_management.snapshot = Some(campfire_application::room::management::Snapshot {
        session: session_id,
        owner: true,
        private_call: false,
        may_prepare_invitation: false,
        mapping_pending: false,
        invitation_expires_at: 0,
        nickname: String::new(),
        revoked: Vec::new(),
        organizers: Vec::new(),
    });
    state.members = (1_u8..=11)
        .map(|number| RoomParticipant {
            advertises_avatar: false,
            avatar: None,
            id: format!("{number:064x}"),
            name: format!("Участник {number:02} · ОченьДлинноеИмяБезПробелов"),
            presence: ProfilePresence {
                mode: Mode::ALL[usize::from(number % 3)],
                status: "Проверка длинного статуса в узкой боковой панели".into(),
                activity: (number % 3 == 0).then(|| "Игра с длинным названием".into()),
            },
            voice_channel: Some(VoiceChannel::General),
            voice_activity: PeerActivity {
                speaking: number % 4 == 0,
                muted: number % 3 == 0,
                deafened: false,
                gain_percent: 100,
            },
            local: number == 1,
            ring_allowed: false,
            contact: None,
            can_add_friend: false,
            sharing: false,
        })
        .collect();
    state.voice.channel = Some(VoiceChannel::General);
    state.call_panel.voice_page = true;
    state.call_panel.streams_only = false;
    state.participants_visible = true;
    state.contacts.apply(ContactEvent::Friends(
        state.members[1..]
            .iter()
            .zip(2u8..)
            .map(|(member, number)| Friend {
                id: [number; 32],
                room_peer: member.id.clone(),
                name: if number % 3 == 0 {
                    member.name.clone()
                } else {
                    format!("Друг {number:02}")
                },
                avatar: None,
            })
            .collect(),
    ));
    for (member, number) in state.members[1..].iter().zip(2u8..) {
        let online = number % 4 != 0;
        state.contacts.apply(ContactEvent::Online {
            contact: [number; 32],
            online,
            presence: if online {
                member.presence.clone()
            } else {
                ProfilePresence {
                    mode: Mode::Invisible,
                    ..ProfilePresence::default()
                }
            },
        });
    }
    state.library.favorite_friends.insert([2; 32]);
    state
}
