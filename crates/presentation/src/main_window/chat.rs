//! Room timeline and composer.

use super::{MainWindow, Message, channel_index, chat_actions};
use crate::room_voice;
use campfire_application::room::{RoomInfo, RoomWorkspace, TextChannel};
use iced::{
    Element, Length,
    widget::{Id, button, column, container, row, scrollable, text, text_input},
};

pub(super) fn view<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    room: &'a RoomInfo,
) -> Element<'a, Message> {
    let copy = state.copy;
    let main_interactive = state.room_input_available();
    let selected = state.drafts.channel();
    let channels = TextChannel::ALL
        .into_iter()
        .fold(row![].spacing(6), |row, channel| {
            row.push(
                button(copy.channels[channel_index(channel)])
                    .style(if selected == channel {
                        button::primary
                    } else {
                        button::secondary
                    })
                    .on_press_maybe(
                        (main_interactive && !state.sending).then_some(Message::Channel(channel)),
                    ),
            )
        });
    let mut messages = column![].spacing(10).padding(8);
    if !state
        .messages
        .iter()
        .any(|message| message.channel == selected && !message.text.is_empty())
    {
        messages = messages.push(text(copy.no_messages));
    }
    for message in state
        .messages
        .iter()
        .filter(|message| message.channel == selected && !message.text.is_empty())
    {
        let author = if message.own {
            copy.you
        } else {
            &message.author
        };
        let mut entry = column![text(author).size(14)].spacing(3);
        if let Some(target) = &message.reply_to {
            let original = state
                .messages
                .iter()
                .find(|original| target.matches(original));
            entry = entry.push(chat_actions::reply_quote(original, copy.chat_actions));
        }
        entry = entry.push(text(&message.text));
        entry = entry.push(
            chat_actions::message_controls(
                message,
                copy.chat_actions,
                main_interactive && state.transition.is_none() && !state.sending,
            )
            .map(Message::ChatActions),
        );
        messages = messages.push(entry);
    }
    let can_send = state.can_send();
    let scroll = scrollable(messages)
        .id(Id::new("chat"))
        .anchor_bottom()
        .height(Length::Fill);
    let composer = row![
        text_input(copy.write_message, state.drafts.text())
            .padding(11)
            .on_input_maybe(
                (main_interactive && !state.sending && state.transition.is_none())
                    .then_some(Message::Draft)
            )
            .on_submit_maybe(can_send.then_some(Message::Send)),
        button(copy.send)
            .padding(10)
            .on_press_maybe(can_send.then_some(Message::Send)),
    ]
    .spacing(8);
    let header = row![
        text(&room.title).size(26).width(Length::Fill),
        chat_actions::pins_button(
            copy.chat_actions,
            main_interactive && state.transition.is_none()
        )
        .map(Message::ChatActions),
        button(copy.history_search.room)
            .on_press_maybe(main_interactive.then_some(Message::OpenHistory { all_rooms: false })),
        button(copy.copy_invite).on_press_maybe(
            (main_interactive && room.invitation.is_some()).then_some(Message::CopyInvitation)
        ),
        button(copy.leave).on_press_maybe(
            (main_interactive && state.can_change_room()).then_some(Message::Leave)
        ),
    ]
    .spacing(10);
    let member_list = state.members.iter().fold(
        column![text((copy.members)(state.members.len())).size(17)].spacing(9),
        |list, member| list.push(text(member)),
    );
    let mut chat = column![
        header,
        room_voice::controls(
            state.voice,
            main_interactive && state.transition.is_none() && !state.voice_pending,
            copy.voice,
        )
        .map(Message::Voice),
        channels,
        row![
            container(scroll)
                .width(Length::Fill)
                .style(container::bordered_box),
            scrollable(member_list).width(170).height(Length::Fill),
        ]
        .spacing(12)
        .height(Length::Fill),
    ];
    if let Some(reply) = state
        .chat_actions
        .reply_banner(copy.chat_actions, main_interactive && !state.sending)
    {
        chat = chat.push(reply.map(Message::ChatActions));
    }
    if let Some(error) = state.chat_actions.error() {
        chat = chat.push(text((copy.chat_actions.error)(error)));
    }
    chat.push(composer)
        .width(Length::Fill)
        .padding(12)
        .spacing(12)
        .into()
}
