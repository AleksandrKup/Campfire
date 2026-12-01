use super::{MainWindow, Message, appearance};
use crate::localization::tr;
use campfire_application::{profile::fingerprints::Fingerprints, room::RoomWorkspace};
use iced::{
    Alignment, Element,
    widget::{button, column, container, row, rule, space, text},
};

pub(super) struct Panel {
    pub peer: Option<String>,
    pub fingerprints: Option<Fingerprints>,
}

pub(super) fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let panel = state.profile_card.as_ref()?;
    let (avatar_key, name, avatar) = if let Some(peer) = &panel.peer {
        let member = state.members.iter().find(|member| &member.id == peer)?;
        (
            member.id.as_str(),
            member.name.as_str(),
            state.member_avatars.get(peer),
        )
    } else {
        let name = state.settings.profile_name();
        (name, name, state.account_avatar.as_ref())
    };
    let mut body = column![
        row![
            appearance::avatar(avatar_key, name, avatar, 48.0),
            container(
                text(name)
                    .size(22)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
            )
            .width(iced::Length::Fill)
            .clip(true),
            appearance::icon_button(
                appearance::Icon::Close,
                appearance::MUTED,
                tr!(close),
                Some(Message::CloseProfileCard),
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        rule::horizontal(1),
    ]
    .spacing(12);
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
    if let Some(peer) = &panel.peer
        && let Some(member) = state.members.iter().find(|member| &member.id == peer)
        && let Some((label, action)) = super::room_management::organizer_action(state, member)
    {
        body = body
            .push(rule::horizontal(1))
            .push(button(label).style(appearance::quiet).on_press(action));
    }
    Some(
        container(body)
            .width(500)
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
                text(label).size(14),
                space::horizontal(),
                button(tr!(copy))
                    .style(appearance::quiet)
                    .on_press_with(|| Message::CopyFingerprint(hash.to_owned())),
            ]
            .align_y(Alignment::Center),
            text(groups).font(iced::Font::MONOSPACE).size(13),
        ]
        .spacing(4),
    )
    .padding(9)
    .style(|theme| appearance::card(theme, 8.0))
    .into()
}
