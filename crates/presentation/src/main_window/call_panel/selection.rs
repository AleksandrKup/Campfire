use super::{CallCopy, MainWindow, Message, appearance};
use crate::localization::tr;
use campfire_application::{
    calls::Request,
    contacts::ContactId,
    room::{RoomWorkspace, VoiceRequest},
    session::SessionId,
};
use iced::{
    Alignment, Element, Font, Length, font,
    widget::{
        Column, button, checkbox, column, container, row, rule, scrollable, space, text, tooltip,
    },
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::main_window) enum Recipient {
    Room(String),
    Contact(ContactId),
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Action {
    Toggle(Recipient, bool),
    SelectAll,
    Clear,
    Close,
    Ring,
    Private,
}

pub(in crate::main_window) struct Selection {
    session: SessionId,
    recipients: BTreeSet<Recipient>,
}

struct Candidate<'a> {
    recipient: Recipient,
    name: &'a str,
    contact: Option<ContactId>,
}

fn candidates<Workspace, Exporter>(state: &MainWindow<Workspace, Exporter>) -> Vec<Candidate<'_>> {
    let mut candidates: Vec<_> = state
        .members
        .iter()
        .filter(|member| member.can_ring())
        .map(|member| Candidate {
            recipient: Recipient::Room(member.id.clone()),
            name: &member.name,
            contact: member.contact.filter(|id| state.contacts.is_online(id)),
        })
        .collect();
    if state.room.as_ref().is_some_and(|room| !room.private_call) {
        candidates.extend(
            state
                .contacts
                .online_friends()
                .filter(|friend| {
                    !state
                        .members
                        .iter()
                        .any(|member| member.contact == Some(friend.id))
                })
                .map(|friend| Candidate {
                    recipient: Recipient::Contact(friend.id),
                    name: &friend.name,
                    contact: Some(friend.id),
                }),
        );
    }
    candidates.sort_by_cached_key(|candidate| {
        (
            matches!(candidate.recipient, Recipient::Contact(_)),
            candidate.name.to_lowercase(),
            candidate.recipient.clone(),
        )
    });
    candidates
}

pub(in crate::main_window) fn open<Workspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
) {
    if let Some(room) = &state.room {
        state.call_panel.selection = Some(Selection {
            session: room.session_id,
            recipients: BTreeSet::new(),
        });
    }
}

pub(in crate::main_window) fn update<Workspace: RoomWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    action: Action,
) {
    let Some(mut selection) = state.call_panel.selection.take() else {
        return;
    };
    let Some(room) = state
        .room
        .as_ref()
        .filter(|room| room.session_id == selection.session)
    else {
        return;
    };
    let candidates = candidates(state);
    match action {
        Action::Close => return,
        Action::SelectAll => {
            selection.recipients = candidates
                .into_iter()
                .map(|candidate| candidate.recipient)
                .collect()
        }
        Action::Clear => selection.recipients.clear(),
        Action::Toggle(recipient, selected) => {
            if selected
                && candidates
                    .iter()
                    .any(|candidate| candidate.recipient == recipient)
            {
                selection.recipients.insert(recipient);
            } else {
                selection.recipients.remove(&recipient);
            }
        }
        Action::Ring => {
            let channel = state.selected_voice_channel();
            if candidates.is_empty() {
                match state.workspace.voice(VoiceRequest::Join(channel)) {
                    Ok(()) => state.voice_pending = true,
                    Err(error) => {
                        state.status = Some(crate::main_window::Status::error(
                            error,
                            state.copy.room_status,
                        ))
                    }
                }
                return;
            }
            let mut peers = BTreeSet::new();
            let mut contacts = BTreeSet::new();
            for candidate in candidates
                .iter()
                .filter(|candidate| selection.recipients.contains(&candidate.recipient))
            {
                match &candidate.recipient {
                    Recipient::Room(peer) => {
                        peers.insert(peer.clone());
                    }
                    Recipient::Contact(contact) => {
                        contacts.insert(*contact);
                    }
                }
            }
            if peers.is_empty() && contacts.is_empty() {
                state.call_panel.selection = Some(selection);
                return;
            }
            state.request_call(Request::RingRoom {
                session: room.session_id,
                channel,
                recipients: Some(peers),
                contacts,
            });
            return;
        }
        Action::Private => {
            if let Some(contacts) = private_contacts(&candidates, &selection.recipients) {
                state.request_call(Request::CallContacts(contacts));
                return;
            }
        }
    }
    state.call_panel.selection = Some(selection);
}

fn private_contacts(
    candidates: &[Candidate<'_>],
    recipients: &BTreeSet<Recipient>,
) -> Option<BTreeSet<ContactId>> {
    let contacts = candidates
        .iter()
        .filter(|candidate| recipients.contains(&candidate.recipient))
        .map(|candidate| candidate.contact)
        .collect::<Option<BTreeSet<_>>>()?;
    (!contacts.is_empty()).then_some(contacts)
}

pub(in crate::main_window) fn view<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    copy: CallCopy,
) -> Option<Element<'_, Message>> {
    let selection = state.call_panel.selection.as_ref()?;
    let room = state
        .room
        .as_ref()
        .filter(|room| room.session_id == selection.session)?;
    let candidates = candidates(state);
    let selected = candidates
        .iter()
        .filter(|candidate| selection.recipients.contains(&candidate.recipient))
        .count();
    let allow_private = private_contacts(&candidates, &selection.recipients).is_some();
    let mut entries = Column::new().spacing(8);
    for candidate in &candidates {
        let (recipient, name) = (&candidate.recipient, candidate.name);
        let location = match recipient {
            Recipient::Room(_) => copy.in_room,
            Recipient::Contact(_) => copy.online_friend,
        };
        entries = entries.push(
            checkbox(selection.recipients.contains(recipient))
                .label(format!("{name} · {location}"))
                .style(appearance::fields::checkbox)
                .on_toggle({
                    let recipient = recipient.clone();
                    move |checked| {
                        Message::CallSelection(Action::Toggle(recipient.clone(), checked))
                    }
                }),
        );
    }
    let mut controls = row![].spacing(8).width(Length::Fill);
    if !candidates.is_empty() {
        controls = controls.push(tooltip(
            button(tr!(start_private_call_with_selected))
                .padding([8, 12])
                .style(appearance::quiet)
                .on_press_maybe(allow_private.then_some(Message::CallSelection(Action::Private))),
            text(tr!(
                a_temporary_call_available_only_to_the_selected_confirmed
            ))
            .size(13),
            tooltip::Position::Top,
        ));
    }
    let controls = controls
        .push(
            button(text(if candidates.is_empty() {
                copy.join_voice.into()
            } else {
                (copy.ring_selected)(selected)
            }))
            .padding([8, 12])
            .style(appearance::accent)
            .on_press_maybe(
                (selected > 0 || candidates.is_empty())
                    .then_some(Message::CallSelection(Action::Ring)),
            ),
        )
        .wrap()
        .align_x(Alignment::End);
    let mut body = column![
        row![
            text(copy.choose).size(22).font(Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            }),
            space().width(Length::Fill),
            appearance::icon_button(
                appearance::Icon::Close,
                appearance::MUTED,
                state.copy.cancel,
                Some(Message::CallSelection(Action::Close)),
            )
        ]
        .align_y(Alignment::Center),
        text(tr!(room, room.title)).size(14),
        text(copy.selection_hint).size(14).color(appearance::MUTED)
    ];
    if candidates.is_empty() {
        body = body.push(text(tr!(there_is_no_one_to_call_members_are_already)).size(14));
    } else {
        body = body
            .push(
                row![
                    button(copy.select_all)
                        .style(appearance::link)
                        .on_press(Message::CallSelection(Action::SelectAll)),
                    button(copy.clear).style(appearance::link).on_press_maybe(
                        (selected > 0).then_some(Message::CallSelection(Action::Clear))
                    )
                ]
                .spacing(8),
            )
            .push(
                container(
                    scrollable(entries)
                        .style(appearance::fields::scrollable)
                        .height(Length::Shrink),
                )
                .max_height(250),
            );
    }
    body = body
        .push(rule::horizontal(1).style(appearance::rule_style))
        .push(controls)
        .spacing(12);
    Some(
        container(body)
            .width(Length::Fill)
            .max_width(480)
            .padding(20)
            .style(appearance::dialog)
            .into(),
    )
}
