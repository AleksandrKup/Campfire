//! Toolbar, timeline, composer and participants of the active room.

use super::{
    MainWindow, Message, appearance, channel_index, chat_actions, contacts, navigation, room_files,
};
use appearance::{Icon, avatar, icon, icon_button};
use campfire_application::{
    chat::{MediaPreview, room_actions::PinScope},
    profile::preferences::ChatDensity,
    room::{RoomInfo, RoomMessage, RoomWorkspace},
};
use iced::{
    Alignment, Element, Length, Padding,
    widget::{Id, button, column, container, row, rule, scrollable, text, text_input, tooltip},
};
use std::borrow::Cow;

const PARTICIPANTS_WIDTH: f32 = 204.0;

pub(super) type MediaCaption = fn(&str, &MediaPreview) -> Option<String>;

pub(super) fn display_text<'a>(
    text: &'a str,
    media: Option<&MediaPreview>,
    caption: MediaCaption,
) -> Cow<'a, str> {
    media
        .and_then(|media| caption(text, media))
        .map_or(Cow::Borrowed(text), Cow::Owned)
}

pub(super) struct TimelineEntry {
    pub(super) message: RoomMessage,
    time: Option<String>,
    body: super::chat_web::Formatted,
}

impl TimelineEntry {
    pub(super) fn new(message: RoomMessage, time_zone: &jiff::tz::TimeZone) -> Self {
        let time = i64::try_from(message.timestamp)
            .ok()
            .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
            .map(|time| {
                time.to_zoned(time_zone.clone())
                    .strftime("%H:%M")
                    .to_string()
            });
        let body = super::chat_web::Formatted::parse(&message.text);
        Self {
            message,
            time,
            body,
        }
    }

    pub(super) fn replace(&mut self, message: RoomMessage, time_zone: &jiff::tz::TimeZone) {
        if self.message.timestamp == message.timestamp {
            if self.message.text != message.text {
                self.body = super::chat_web::Formatted::parse(&message.text);
            }
            self.message = message;
        } else {
            *self = Self::new(message, time_zone);
        }
    }
}

pub(super) fn view<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    room: &'a RoomInfo,
) -> Element<'a, Message> {
    let copy = state.copy;
    let room_ready = state.room_input_available() && state.transition.is_none();
    let mut center = column![
        header(state, room, room_ready),
        rule::horizontal(1).style(separator)
    ];
    if let Some(banner) = state.settings.update_banner() {
        center = center.push(banner.map(Message::Settings));
    }
    if let Some(status) = &state.status {
        center = center.push(notice(status.text(), copy.dismiss_notice));
    }
    if state.call_chat_visible() {
        center = center.push(
            iced::widget::keyed_column([(
                (room.session_id, state.drafts.channel()),
                timeline(state, room_ready),
            )])
            .width(Length::Fill)
            .height(Length::Fill),
        );
        if let Some(error) = state.chat_actions.error() {
            center = center.push(error_notice((copy.chat_actions.error)(error)));
        }
        if let Some(error) = state.reactions.error() {
            center = center.push(error_notice((copy.reactions.error)(error)));
        }
        if let Some(error) = state.files.error() {
            center = center.push(error_notice((copy.files.error)(error)));
        }
        center = center.push(composer(state, room_ready));
    }
    let center = container(center)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(appearance::chat);
    let mut workspace = row![center].height(Length::Fill);
    if state.participants_visible {
        workspace = workspace
            .push(rule::vertical(navigation::DIVIDER_WIDTH).style(separator))
            .push(participants(state, room, room_ready));
    }
    workspace.into()
}

pub(super) fn notice<'a>(status: &'a str, close: &'static str) -> Element<'a, Message> {
    appearance::notice_frame(
        row![
            text(status)
                .size(15)
                .width(Length::Fill)
                .align_x(Alignment::End),
            button(text(close).size(15))
                .style(appearance::quiet)
                .on_press(Message::DismissStatus),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into(),
    )
}

fn header<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    room: &'a RoomInfo,
    room_ready: bool,
) -> Element<'a, Message> {
    let copy = state.copy;
    let channel = copy.channels[channel_index(state.drafts.channel())].to_lowercase();
    let sidebars =
        navigation::RAIL_WIDTH + navigation::SIDEBAR_WIDTH + 2.0 * navigation::DIVIDER_WIDTH;
    let participants = if state.participants_visible {
        PARTICIPANTS_WIDTH + navigation::DIVIDER_WIDTH
    } else {
        0.0
    };
    let width = state.window_width / state.settings.interface_preferences().scale.factor();
    let compact = width - sidebars - participants < 660.0;
    let voice_available = room_ready && !state.voice_pending;
    let (voice_label, voice_action) = if state.voice.channel.is_some() {
        (copy.call.title, Message::ShowCall)
    } else {
        (copy.place_call, Message::ChooseCall)
    };
    let actions = row![
        icon_button(
            Icon::Search,
            appearance::MUTED,
            copy.history_search.room,
            room_ready.then_some(Message::OpenHistory { all_rooms: false }),
        ),
        toolbar_button(
            Icon::Pin,
            copy.room_pins_short,
            compact,
            room_ready.then_some(Message::ChatActions(chat_actions::Message::LoadPins(
                PinScope::Shared,
            ))),
        ),
        toolbar_button(
            Icon::Attachment,
            copy.room_attachments_short,
            compact,
            room_ready.then_some(Message::Files(room_files::Message::List)),
        ),
        state
            .screen_share
            .controls(room_ready)
            .map(Message::ScreenShare),
        button(text(voice_label).size(15))
            .padding([8, 10])
            .style(if state.voice.channel.is_some() {
                appearance::quiet
            } else {
                appearance::accent
            })
            .on_press_maybe(voice_available.then_some(voice_action)),
        icon_button(
            Icon::Invite,
            appearance::MUTED,
            copy.copy_invite,
            (room_ready && room.invitation.is_some()).then_some(Message::CopyInvitation),
        ),
        tooltip(
            button(icon(
                Icon::Friends,
                22.0,
                if state.participants_visible {
                    state.settings.theme().palette().primary
                } else {
                    appearance::MUTED
                },
            ))
            .padding(6)
            .style(move |theme, status| {
                let style = appearance::muted(theme, status);
                if state.participants_visible && status == button::Status::Active {
                    style.with_background(appearance::input(theme))
                } else {
                    style
                }
            })
            .on_press(Message::ToggleParticipants),
            text(copy.participants_toggle).size(13),
            tooltip::Position::Bottom,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let toolbar = row![
        icon(Icon::Chat, 21.0, appearance::MUTED),
        column![
            text(format!("# {channel}"))
                .size(18)
                .wrapping(iced::widget::text::Wrapping::None),
            text(&room.title)
                .size(12)
                .color(appearance::MUTED)
                .wrapping(iced::widget::text::Wrapping::None),
        ]
        .spacing(2)
        .width(Length::Fill)
        .clip(true),
        actions,
    ]
    .align_y(Alignment::Center)
    .spacing(9);
    container(toolbar)
        .padding([9, 10])
        .width(Length::Fill)
        .style(appearance::sidebar)
        .into()
}

fn toolbar_button(
    kind: Icon,
    label: &'static str,
    compact: bool,
    action: Option<Message>,
) -> Element<'static, Message> {
    if compact {
        icon_button(kind, appearance::MUTED, label, action)
    } else {
        button(text(label).size(15))
            .padding([8, 6])
            .style(appearance::quiet)
            .on_press_maybe(action)
            .into()
    }
}

fn timeline<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    room_ready: bool,
) -> Element<'_, Message> {
    let selected = state.drafts.channel();
    let mut messages = state
        .messages
        .iter()
        .filter(|entry| {
            let message = &entry.message;
            message.channel == selected
                && (!message.text.is_empty()
                    || message.media.is_some()
                    || !message.attachments.is_empty()
                    || message.deleted)
        })
        .peekable();
    let density = state.settings.interface_preferences().chat_density;
    let (spacer, padding) = match density {
        ChatDensity::Comfortable => (16.0, [26, 20]),
        ChatDensity::Compact => (6.0, [18, 20]),
    };
    let mut entries = column![]
        .spacing(spacer + density.message_gap())
        .padding(padding)
        .width(Length::Fill);
    if messages.peek().is_none() {
        entries = entries.push(
            text(state.copy.no_messages)
                .size(15)
                .color(appearance::MUTED),
        );
    }
    for entry in messages {
        entries = entries.push(timeline_entry(state, entry, room_ready, density));
    }
    scrollable(entries)
        .id(Id::new("chat"))
        .anchor_bottom()
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn timeline_entry<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    entry: &'a TimelineEntry,
    room_ready: bool,
    density: ChatDensity,
) -> Element<'a, Message> {
    let copy = state.copy;
    let message = &entry.message;
    let can_act = room_ready && !state.sending;
    let mut title = row![text(&message.author).size(15),]
        .align_y(Alignment::Center)
        .spacing(8);
    if let Some(time) = entry.time.as_deref() {
        title = title.push(text(time).size(12).color(appearance::MUTED));
    }
    if !message.deleted {
        title = title.push(
            chat_actions::inline_actions(message, &state.chat_actions, copy.chat_actions, can_act)
                .map(Message::ChatActions),
        );
    }
    let mut details = column![title.wrap()]
        .spacing(f32::from(density.message_margin()))
        .width(Length::Fill);
    if let Some(target) = &message.reply_to {
        let original = state
            .messages
            .iter()
            .map(|entry| &entry.message)
            .find(|original| target.matches(original));
        details = details.push(chat_actions::reply_quote(original, copy.chat_actions));
    }
    if message.deleted {
        details = details.push(text(copy.message_deleted).size(15).color(appearance::MUTED));
    } else {
        if !message.text.is_empty() || message.media.is_some() {
            details = details.push(
                match display_text(
                    &message.text,
                    message.media.as_ref(),
                    copy.chat_actions.media_caption,
                ) {
                    Cow::Borrowed(body) => {
                        entry.body.view(body, &state.chat_web).map(Message::ChatWeb)
                    }
                    Cow::Owned(caption) => text(caption).size(15).into(),
                },
            );
        }
        if !message.attachments.is_empty() {
            details = details.push(
                state
                    .files
                    .attachments(message, copy.files, room_ready)
                    .map(Message::Files),
            );
        }
        if let Some(reactions) = state.reactions.view(message, copy.reactions, room_ready) {
            details = details.push(reactions.map(Message::Reactions));
        }
        if let Some(actions) =
            chat_actions::message_controls(message, &state.chat_actions, copy.chat_actions, can_act)
        {
            details = details.push(
                row![
                    actions.map(Message::ChatActions),
                    state
                        .reactions
                        .add_button(message, copy.reactions, room_ready)
                        .map(Message::Reactions),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
                .wrap(),
            );
        }
    }
    let mut entry = row![].spacing(12);
    if density == ChatDensity::Comfortable {
        let image = if message.own {
            state.account_avatar.as_ref()
        } else {
            state.member_avatars.get(&message.author_id).or_else(|| {
                state.contacts.room_avatar(&message.author_id).filter(|_| {
                    !state
                        .members
                        .iter()
                        .any(|peer| peer.id == message.author_id && !peer.advertises_avatar)
                })
            })
        };
        entry = entry.push(avatar(&message.author_id, &message.author, image, 36.0));
    }
    // Repaint the whole row when TinySkia adds this message to the timeline.
    container(entry.push(details))
        .width(Length::Fill)
        .style(appearance::chat)
        .into()
}

fn composer<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    room_ready: bool,
) -> Element<'_, Message> {
    let copy = state.copy;
    let can_send = state.can_send();
    let channel = copy.channels[channel_index(state.drafts.channel())].to_lowercase();
    let placeholder = (copy.composer_placeholder)(&channel);
    let input = row![
        icon_button(
            Icon::Plus,
            appearance::MUTED,
            copy.files.attach,
            (room_ready && !state.files.is_sending())
                .then_some(Message::Files(room_files::Message::Pick)),
        ),
        text_input(&placeholder, state.drafts.text())
            .padding([10, 1])
            .size(15)
            .width(Length::Fill)
            .style(appearance::composer_input)
            .on_input_maybe((room_ready && !state.sending).then_some(Message::Draft))
            .on_submit_maybe(can_send.then_some(Message::Send)),
        icon_button(
            Icon::Send,
            if can_send {
                appearance::TEXT
            } else {
                appearance::MUTED.scale_alpha(0.55)
            },
            copy.send,
            can_send.then_some(Message::Send),
        ),
    ]
    .spacing(7)
    .align_y(Alignment::Center);
    let mut content = column![rule::horizontal(1).style(separator)].spacing(9);
    if let Some(reply) = state
        .chat_actions
        .reply_banner(copy.chat_actions, room_ready && !state.sending)
    {
        content = content.push(reply.map(Message::ChatActions));
    }
    content
        .push(
            container(input)
                .width(Length::Fill)
                .padding([5, 6])
                .style(|theme| appearance::rounded(appearance::input(theme), 14.0)),
        )
        .padding(Padding::from([0, 20]).bottom(18))
        .into()
}

fn participants<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    room: &'a RoomInfo,
    room_ready: bool,
) -> Element<'a, Message> {
    let copy = state.copy;
    let mut members = column![].spacing(12);
    for member in &state.members {
        let mut item = row![
            avatar(
                &member.id,
                &member.name,
                state.member_avatars.get(&member.id),
                32.0
            ),
            column![
                text(&member.name)
                    .size(15)
                    .wrapping(iced::widget::text::Wrapping::None),
                text(copy.online).size(14).color(appearance::ONLINE),
            ]
            .spacing(3)
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if member.can_add_friend {
            let control = button(icon(Icon::Invite, 17.0, appearance::MUTED))
                .style(appearance::muted)
                .padding(4);
            let control = if room_ready {
                control.on_press_with(move || {
                    Message::Contacts(contacts::Message::Manage(
                        contacts::ManagementRequest::Add {
                            room_id: room.id.clone(),
                            peer: member.id.clone(),
                        },
                    ))
                })
            } else {
                control
            };
            item = item.push(tooltip(
                control,
                text(copy.contacts.add_friend).size(13),
                tooltip::Position::Bottom,
            ));
        }
        members = members.push(item);
    }
    container(
        column![
            text((copy.members)(state.members.len()))
                .size(13)
                .color(appearance::MUTED),
            scrollable(members).height(Length::Fill),
        ]
        .spacing(19),
    )
    .padding([26, 12])
    .width(PARTICIPANTS_WIDTH)
    .height(Length::Fill)
    .style(appearance::sidebar)
    .into()
}

fn separator(theme: &iced::Theme) -> rule::Style {
    rule::Style {
        color: appearance::divider(theme),
        ..rule::default(theme)
    }
}

fn error_notice<'a>(message: impl iced::widget::text::IntoFragment<'a>) -> Element<'a, Message> {
    container(text(message).size(14).color(appearance::DANGER))
        .width(Length::Fill)
        .padding([5, 20])
        .into()
}
