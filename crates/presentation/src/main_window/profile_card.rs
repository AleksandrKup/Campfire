use super::{MainWindow, Message, appearance};
use crate::localization::tr;
use campfire_application::{profile::fingerprints::Fingerprints, room::RoomWorkspace};
use iced::{
    Alignment, Element, Length,
    widget::{button, column, container, row, rule, scrollable, text},
};

pub(super) struct Panel {
    pub peer: Option<String>,
    pub fingerprints: Option<Fingerprints>,
    pub show_fingerprints: bool,
}

pub(super) fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let panel = state.profile_card.as_ref()?;
    let (avatar_key, name, avatar) = if let Some(peer) = &panel.peer {
        if let Some(member) = state.members.iter().find(|member| &member.id == peer) {
            (
                member.id.as_str(),
                member.name.as_str(),
                state
                    .member_avatars
                    .get(peer)
                    .or_else(|| state.contacts.room_avatar(peer)),
            )
        } else {
            let friend = state.contacts.friend_by_peer(peer)?;
            (
                friend.room_peer.as_str(),
                friend.name.as_str(),
                state.contacts.room_avatar(peer),
            )
        }
    } else {
        let name = state.settings.profile_name();
        (name, name, state.account_avatar.as_ref())
    };
    let header = row![
        appearance::avatar(avatar_key, name, avatar, 48.0),
        container(
            text(name)
                .size(22)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
        )
        .width(Length::Fill)
        .clip(true),
        appearance::icon_button(
            appearance::Icon::Close,
            appearance::MUTED,
            tr!(close),
            Some(Message::CloseProfileCard),
        ),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    let mut body = column![].spacing(12);
    if let Some(member) = panel
        .peer
        .as_ref()
        .and_then(|peer| state.members.iter().find(|member| &member.id == peer))
    {
        body = body.push(
            text(state.copy.settings.status.mode(member.presence.mode))
                .size(13)
                .color(appearance::presence_color(member.presence.mode)),
        );
        if !member.presence.status.is_empty() {
            body = body.push(text(&member.presence.status).size(14));
        }
        if let Some(activity) = &member.presence.activity {
            body = body.push(
                text((state.copy.settings.game_activity.playing)(activity))
                    .size(13)
                    .color(appearance::MUTED),
            );
        }
        if !member.local {
            body = body.push(
                column![
                    text(state.copy.call.participant_voice.gain)
                        .size(13)
                        .color(appearance::MUTED),
                    state
                        .participant_voice
                        .controls(
                            member,
                            state.copy.call.participant_voice,
                            state.transition.is_none()
                        )
                        .map(Message::ParticipantVoice),
                ]
                .spacing(6),
            );
        }
    } else if let Some(peer) = &panel.peer
        && let Some(friend) = state.contacts.friend_by_peer(peer)
    {
        body = body
            .push(
                text(if state.contacts.is_online(&friend.id) {
                    state.copy.contacts.online
                } else {
                    state.copy.contacts.offline
                })
                .size(13)
                .color(appearance::MUTED),
            )
            .push(
                column![
                    text(state.copy.call.participant_voice.gain)
                        .size(13)
                        .color(appearance::MUTED),
                    state
                        .participant_voice
                        .controls_for(
                            peer,
                            state.contacts.voice_gain(peer),
                            state.copy.call.participant_voice,
                            state.transition.is_none()
                        )
                        .map(Message::ParticipantVoice),
                ]
                .spacing(6),
            );
    }
    if let Some(peer) = &panel.peer
        && let Some(member) = state.members.iter().find(|member| &member.id == peer)
        && let Some((label, action)) = super::room_management::organizer_action(state, member)
    {
        body = body
            .push(rule::horizontal(1).style(appearance::rule_style))
            .push(button(label).style(appearance::quiet).on_press(action));
    }
    body = body.push(
        button(text(tr!(profile_security_keys)).size(13))
            .style(appearance::link)
            .on_press(Message::ToggleProfileFingerprints),
    );
    if panel.show_fingerprints {
        if let Some(keys) = &panel.fingerprints
            && (keys.room.is_some() || keys.contact.is_some())
        {
            body = body.push(
                text(tr!(profile_fingerprint_help))
                    .size(13)
                    .color(appearance::MUTED),
            );
            if let Some(room) = &keys.room {
                body = body.push(fingerprint(tr!(profile_room_fingerprint), room));
            }
            if let Some(contact) = &keys.contact {
                body = body.push(fingerprint(tr!(profile_contact_fingerprint), contact));
            }
        } else {
            body = body.push(
                text(tr!(profile_fingerprint_waiting))
                    .size(13)
                    .color(appearance::MUTED),
            );
        }
    }
    Some(
        container(
            column![
                header,
                rule::horizontal(1).style(appearance::rule_style),
                scrollable(body).style(appearance::fields::scrollable),
            ]
            .spacing(12),
        )
        .width(Length::Fill)
        .max_width(420)
        .max_height(560)
        .padding(18)
        .style(appearance::dialog)
        .into(),
    )
}

fn fingerprint<'a>(label: &'static str, hash: &'a str) -> Element<'a, Message> {
    let groups = (0..hash.len())
        .step_by(8)
        .filter_map(|start| hash.get(start..(start + 8).min(hash.len())))
        .collect::<Vec<_>>()
        .join(" ");
    container(
        column![
            row![
                text(label)
                    .size(14)
                    .width(Length::Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                button(tr!(copy))
                    .style(appearance::quiet)
                    .on_press_with(|| Message::CopyFingerprint(hash.to_owned())),
            ]
            .align_y(Alignment::Center),
            text(groups)
                .font(iced::Font::MONOSPACE)
                .size(13)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(4),
    )
    .padding(9)
    .style(|theme| appearance::card(theme, 8.0))
    .into()
}
