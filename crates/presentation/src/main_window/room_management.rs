use super::{MainWindow, Message, appearance};
use crate::localization::tr;
use campfire_application::contacts::RoomParticipant;
use campfire_application::room::{
    RoomWorkspace,
    management::{Error, Lifetime, Request, Snapshot},
};
use iced::{
    Alignment, Element, Length,
    widget::{button, column, container, row, rule, scrollable, space, text, text_input},
};

#[derive(Clone, Debug)]
pub(super) enum Action {
    Open,
    Close,
    Key(String),
    Nickname(String),
    Lifetime(Lifetime),
    Request(Request),
}

#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    pub snapshot: Option<Snapshot>,
    pub error: Option<Error>,
    key: String,
    nickname: Option<String>,
    lifetime: Lifetime,
}

pub(super) fn update<Workspace: RoomWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    action: Action,
) {
    let panel = &mut state.room_management;
    match action {
        Action::Open if state.transition.is_none() && state.room.is_some() => {
            panel.open = true;
            panel.error = None;
            panel.nickname = None;
        }
        Action::Close => panel.open = false,
        Action::Key(key) if panel.open => panel.key = key.chars().take(64).collect(),
        Action::Nickname(nickname) if panel.open => {
            panel.nickname = Some(nickname.chars().take(40).collect());
        }
        Action::Lifetime(lifetime) if panel.open => panel.lifetime = lifetime,
        Action::Request(request) if state.transition.is_none() => {
            if let Some(room) = state.room.as_ref() {
                panel.error = state
                    .workspace
                    .manage_room(room.session_id, request)
                    .err()
                    .map(|_| Error::Queue);
            }
        }
        _ => {}
    }
}

pub(super) fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let panel = &state.room_management;
    let snapshot = panel.snapshot.as_ref().filter(|_| panel.open)?;
    let room = state.room.as_ref()?;
    let now = jiff::Timestamp::now().as_second().max(0) as u64;
    let valid = snapshot.invitation_expires_at > now && !snapshot.mapping_pending;
    let mut body = column![text(&room.title).size(16)].spacing(9);
    if snapshot.mapping_pending {
        body = body.push(text(tr!(room_policy_mapping)).size(13));
    } else if valid {
        if let Ok(timestamp) = jiff::Timestamp::from_second(snapshot.invitation_expires_at as i64) {
            let deadline = timestamp
                .to_zoned(state.time_zone.clone())
                .strftime("%Y-%m-%d %H:%M")
                .to_string();
            body = body.push(text(tr!(room_policy_expires, deadline = deadline)).size(13));
        }
    } else {
        body = body.push(text(tr!(room_policy_expired)).size(13));
    }
    if !snapshot.private_call {
        let nickname = panel.nickname.as_deref().unwrap_or(&snapshot.nickname);
        body = body
            .push(
                row![
                    control(tr!(copy_invite), valid.then_some(Request::CopyInvitation)),
                    control(
                        tr!(room_policy_prepare),
                        (valid && snapshot.may_prepare_invitation)
                            .then_some(Request::PrepareInvitationHere)
                    ),
                ]
                .spacing(8)
                .wrap(),
            )
            .push(rule::horizontal(1))
            .push(text(tr!(room_policy_nickname)).size(16))
            .push(
                row![
                    text_input(state.settings.profile_name(), nickname)
                        .style(appearance::fields::text_input)
                        .on_input(|nickname| Message::RoomManagement(Action::Nickname(nickname))),
                    control(
                        tr!(save),
                        (nickname.trim() != snapshot.nickname)
                            .then(|| Request::SetNickname(nickname.to_owned()))
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .push(text(tr!(room_policy_nickname_hint)).size(12));
    }
    if snapshot.owner && !snapshot.private_call {
        let selected = panel.lifetime;
        let lifetimes = row(Lifetime::ALL
            .into_iter()
            .zip([
                tr!(room_policy_hour),
                tr!(room_policy_day),
                tr!(room_policy_week),
            ])
            .map(|(lifetime, label)| {
                button(label)
                    .style(if lifetime == selected {
                        appearance::selected
                    } else {
                        appearance::quiet
                    })
                    .on_press(Message::RoomManagement(Action::Lifetime(lifetime)))
                    .into()
            }))
        .spacing(5);
        body = body
            .push(text(tr!(room_policy_duration)).size(14))
            .push(
                row![
                    lifetimes,
                    control(
                        tr!(room_policy_renew),
                        Some(Request::CreateInvitation(selected))
                    )
                ]
                .spacing(8)
                .wrap(),
            )
            .push(rule::horizontal(1))
            .push(text(tr!(room_policy_keys)).size(17))
            .push(
                text_input(tr!(room_policy_member_key), &panel.key)
                    .style(appearance::fields::text_input)
                    .on_input(|key| Message::RoomManagement(Action::Key(key))),
            )
            .push(
                row![
                    control(
                        tr!(room_policy_revoke_access),
                        (!panel.key.trim().is_empty()).then(|| Request::SetAccess {
                            member: panel.key.clone(),
                            revoked: true
                        })
                    ),
                    control(
                        tr!(room_policy_allow_approval),
                        (!panel.key.trim().is_empty()).then(|| Request::SetOrganizer {
                            member: panel.key.clone(),
                            may_admit: true
                        })
                    ),
                ]
                .spacing(8)
                .wrap(),
            );
    }
    if !snapshot.revoked.is_empty() {
        body = body.push(text(tr!(room_policy_revoked)).size(16));
        for member in &snapshot.revoked {
            body = body.push(
                row![
                    column![text(&member.name), text(&member.member).size(12)]
                        .spacing(3)
                        .width(Length::Fill),
                    control(
                        tr!(room_policy_restore),
                        snapshot.owner.then(|| Request::SetAccess {
                            member: member.member.clone(),
                            revoked: false,
                        })
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
    }
    if !snapshot.organizers.is_empty() {
        body = body.push(text(tr!(room_policy_organizers)).size(16));
        for organizer in &snapshot.organizers {
            let active = organizer.may_admit && organizer.expires_at > now;
            let status = if active {
                tr!(room_policy_approval_active)
            } else if organizer.may_admit {
                tr!(room_policy_approval_expired)
            } else {
                tr!(room_policy_approval_revoked)
            };
            body = body.push(
                column![
                    row![
                        text(&organizer.name).width(Length::Fill),
                        control(
                            tr!(room_policy_allow_approval),
                            snapshot.owner.then(|| Request::SetOrganizer {
                                member: organizer.member.clone(),
                                may_admit: true,
                            })
                        ),
                        control(
                            tr!(room_policy_revoke_approval),
                            (snapshot.owner && organizer.may_admit).then(|| {
                                Request::SetOrganizer {
                                    member: organizer.member.clone(),
                                    may_admit: false,
                                }
                            })
                        ),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    text(status).size(13),
                ]
                .spacing(3),
            );
        }
    }
    if let Some(error) = panel.error {
        let label = match error {
            Error::RoomChanged => tr!(room_policy_room_changed),
            Error::Permission => tr!(room_policy_permission),
            Error::InvalidMember => tr!(room_policy_invalid_key),
            Error::InvitationUnavailable => tr!(room_policy_unavailable),
            Error::InvalidNickname => tr!(room_policy_nickname_invalid),
            Error::SaveNickname => tr!(room_policy_nickname_failed),
            Error::Queue => tr!(room_policy_queue),
        };
        body = body.push(text(label).size(14).color(appearance::DANGER));
    }
    if let Some(status) = state.notice_text() {
        body = body.push(text(status).size(13));
    }
    Some(
        container(
            column![
                row![
                    text(tr!(room_policy_title)).size(21),
                    space::horizontal(),
                    appearance::icon_button(
                        appearance::Icon::Close,
                        appearance::MUTED,
                        tr!(close),
                        Some(Message::RoomManagement(Action::Close)),
                    ),
                ]
                .align_y(Alignment::Center),
                scrollable(body).style(appearance::fields::scrollable),
            ]
            .spacing(14),
        )
        .width(Length::Fill)
        .max_width(620)
        .max_height(640)
        .padding(18)
        .style(appearance::dialog)
        .into(),
    )
}

fn control(label: &'static str, request: Option<Request>) -> Element<'static, Message> {
    button(text(label).size(13))
        .style(appearance::quiet)
        .on_press_maybe(request.map(|request| Message::RoomManagement(Action::Request(request))))
        .into()
}

pub(super) fn organizer_action<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    member: &RoomParticipant,
) -> Option<(&'static str, Message)> {
    let snapshot = state.room_management.snapshot.as_ref()?;
    let room = state.room.as_ref()?;
    if member.local
        || snapshot.session != room.session_id
        || !snapshot.owner
        || snapshot.private_call
    {
        return None;
    }
    let now = jiff::Timestamp::now().as_second().max(0) as u64;
    let active = snapshot
        .organizers
        .iter()
        .any(|entry| entry.member == member.id && entry.may_admit && entry.expires_at > now);
    if !active
        && snapshot
            .revoked
            .iter()
            .any(|entry| entry.member == member.id)
    {
        return None;
    }
    let label = if active {
        tr!(room_policy_revoke_approval)
    } else {
        tr!(quick_allow_approval)
    };
    Some((
        label,
        Message::RoomManagement(Action::Request(Request::SetOrganizer {
            member: member.id.clone(),
            may_admit: !active,
        })),
    ))
}
