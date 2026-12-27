//! Toolbar, timeline, composer and participants of the active room.

use super::{
    MainWindow, Message, appearance, channel_index, chat_actions, chat_media, chat_mentions,
    contacts, context_menu, navigation, room_files,
};
use appearance::{Icon, avatar, icon, icon_button};
use campfire_application::{
    chat::{MediaPreview, room_actions::PinScope},
    contacts::RoomParticipant,
    profile::preferences::{ChatDensity, ThemeChoice},
    room::{RoomInfo, RoomMessage, RoomWorkspace},
};
use iced::{
    Alignment, Element, Font, Length, Padding, font,
    widget::{Id, button, column, container, responsive, row, rule, scrollable, text, tooltip},
};
use std::{borrow::Cow, collections::HashMap};

const CONVERSATION_WIDTH: f32 = 860.0;
const CONVERSATION_GUTTER: u16 = 24;

pub(super) type MediaCaption = fn(&str, &MediaPreview) -> Option<String>;

pub(super) fn archive_timestamp(timestamp: u64) -> String {
    i64::try_from(timestamp)
        .ok()
        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
        .map(|time| {
            time.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d.%m.%Y %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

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
    pub(super) widget_id: Id,
    time: Option<String>,
    body: super::chat_web::Formatted,
}

impl TimelineEntry {
    pub(super) fn new(
        message: RoomMessage,
        time_zone: &jiff::tz::TimeZone,
        members: &[RoomParticipant],
    ) -> Self {
        let time = i64::try_from(message.timestamp)
            .ok()
            .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
            .map(|time| {
                time.to_zoned(time_zone.clone())
                    .strftime("%H:%M")
                    .to_string()
            });
        let body = super::chat_web::Formatted::parse_room(&message.text, members);
        Self {
            message,
            widget_id: Id::unique(),
            time,
            body,
        }
    }

    pub(super) fn replace(
        &mut self,
        message: RoomMessage,
        time_zone: &jiff::tz::TimeZone,
        members: &[RoomParticipant],
    ) {
        if self.message.timestamp == message.timestamp {
            if self.message.text != message.text {
                self.body = super::chat_web::Formatted::parse_room(&message.text, members);
            }
            self.message = message;
        } else {
            let widget_id = self.widget_id.clone();
            *self = Self::new(message, time_zone, members);
            self.widget_id = widget_id;
        }
    }

    pub(super) fn refresh_mentions(&mut self, members: &[RoomParticipant]) {
        if self.message.text.contains("<@") {
            self.body = super::chat_web::Formatted::parse_room(&self.message.text, members);
        }
    }
}

pub(super) fn view<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    room: &'a RoomInfo,
    modal_visible: bool,
) -> Element<'a, Message> {
    let copy = state.copy;
    let room_ready = state.room_input_available() && state.transition.is_none();
    let mut center = column![
        header(state, room, room_ready),
        rule::horizontal(1).style(appearance::rule_style)
    ];
    let mut notices = column![];
    if let Some(banner) = state.settings.update_banner() {
        notices = notices.push(banner.map(Message::Settings));
    }
    if let Some(notice_text) = state.notice_text() {
        notices = notices.push(notice(notice_text, copy.dismiss_notice));
    }
    center = center.push(notices);
    if state.call_stage_active() {
        let height = state.call_chat_visible().then(|| state.call_grid_height());
        center = center.push(super::call_panel::inline(state, height, modal_visible));
    }
    if state.call_chat_visible() {
        let channel = state.drafts.channel();
        if let Some(unread) = state
            .unread
            .get(&room.id)
            .map(|unread| unread.channel(channel))
            && let Some(target) = &unread.first
        {
            center = center.push(
                row![
                    text(format!(
                        "{} · {}",
                        crate::localization::tr!(chat_unread),
                        unread.count
                    ))
                    .size(12),
                    button(crate::localization::tr!(chat_first_unread))
                        .style(appearance::quiet)
                        .on_press_maybe(room_ready.then(|| {
                            Message::JumpToChat(super::timeline::Jump {
                                room: room.id.clone(),
                                channel,
                                target: target.clone(),
                            })
                        })),
                    button(crate::localization::tr!(chat_mark_read))
                        .style(appearance::quiet)
                        .on_press_maybe(
                            room_ready
                                .then(|| { Message::MarkChatRead(room.id.clone(), Some(channel)) })
                        ),
                ]
                .spacing(4)
                .padding([0, 10])
                .wrap()
                .align_x(iced::Alignment::Center),
            );
        }
        let history = iced::widget::keyed_column([(
            (room.session_id, state.drafts.channel()),
            timeline(state, room_ready),
        )])
        .width(Length::Fill)
        .height(Length::Fill);
        let mut feedback = column![];
        if state.timeline.browsing_archive() {
            feedback = feedback.push(
                button(crate::localization::tr!(timeline_latest))
                    .style(appearance::quiet)
                    .on_press(Message::TimelineLatest),
            );
        }
        if state.timeline.failed {
            feedback = feedback.push(error_notice(crate::localization::tr!(timeline_unavailable)));
        }
        if let Some(error) = state.chat_actions.error() {
            feedback = feedback.push(error_notice((copy.chat_actions.error)(error)));
        }
        if let Some(error) = state.reactions.error() {
            feedback = feedback.push(error_notice((copy.reactions.error)(error)));
        }
        if let Some(error) = state.files.error() {
            feedback = feedback.push(error_notice((copy.files.error)(error)));
        }
        center = chat_stack(
            center,
            history.into(),
            feedback,
            composer(state, room_ready),
        );
    }
    let center = container(center)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(appearance::workspace);
    use super::panel_focus::Panel;
    let mut workspace = row![Panel::Content.wrap(center)].height(Length::Fill);
    if state.quality_open {
        workspace = workspace
            .push(navigation::separator())
            .push(Panel::Members.wrap(super::quality::view(state)));
    } else if state.participants_visible && !state.history_search.is_open() {
        workspace = workspace
            .push(super::sidebar_resize::divider(
                super::sidebar_resize::Side::Members,
            ))
            .push(Panel::Members.wrap(participants(state, room, room_ready)));
    }
    workspace.into()
}

// Iced reconciles unkeyed siblings by position. Keep the timeline and
// editor in fixed slots when a window regains focus and clears unread
// messages, or a status line appears during typing.
pub(super) fn chat_stack<'a>(
    heading: iced::widget::Column<'a, Message>,
    history: Element<'a, Message>,
    feedback: iced::widget::Column<'a, Message>,
    composer: Element<'a, Message>,
) -> iced::widget::Column<'a, Message> {
    column![heading, history, feedback, composer]
}

pub(super) fn notice<'a>(status: &'a str, close: &'static str) -> Element<'a, Message> {
    appearance::notice_frame(
        row![
            text(status).size(14).width(Length::Fill),
            appearance::sized_call_icon(
                Icon::Close,
                false,
                close,
                Some(Message::DismissStatus),
                24.0
            ),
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
    container(responsive(move |available| {
        header_contents(state, room, room_ready, available.width)
    }))
    .height(navigation::HEADER_HEIGHT)
    .width(Length::Fill)
    .style(appearance::workspace)
    .into()
}

fn header_contents<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    room: &RoomInfo,
    room_ready: bool,
    available_width: f32,
) -> Element<'a, Message> {
    let copy = state.copy;
    let channel = copy.channels[channel_index(state.drafts.channel())].to_lowercase();
    let compact = available_width < 690.0;
    let accent = state.settings.theme().palette().primary;
    let participants_visible =
        state.participants_visible && !state.quality_open && !state.history_search.is_open();
    let tools =
        row![
            icon_button(
                Icon::Search,
                if state.history_search.is_open() {
                    accent
                } else {
                    appearance::MUTED
                },
                crate::localization::tr!(search_history_ctrl_f),
                room_ready.then_some(Message::OpenHistory { all_rooms: false }),
            ),
            icon_button(
                Icon::Pin,
                appearance::MUTED,
                copy.room_pins_short,
                room_ready.then_some(Message::ChatActions(chat_actions::Message::LoadPins(
                    PinScope::Shared,
                ))),
            ),
            icon_button(
                Icon::Attachment,
                appearance::MUTED,
                copy.room_attachments_short,
                room_ready.then_some(Message::Files(room_files::Message::List)),
            ),
            icon_button(
                Icon::Invite,
                appearance::MUTED,
                if room.invitation.is_some() {
                    copy.copy_invite
                } else {
                    crate::localization::tr!(room_invitation_menu)
                },
                room_ready
                    .then(|| {
                        if room.invitation.is_some() {
                            Some(Message::CopyInvitation)
                        } else {
                            state.room_management.snapshot.as_ref().map(|_| {
                                Message::RoomManagement(super::room_management::Action::Open)
                            })
                        }
                    })
                    .flatten(),
            ),
            tooltip(
                button(icon(
                    Icon::Friends,
                    18.0,
                    if participants_visible {
                        accent
                    } else {
                        appearance::MUTED
                    },
                ))
                .padding(7)
                .style(if participants_visible {
                    appearance::navigation_selection
                } else {
                    appearance::link
                })
                .on_press(Message::ToggleParticipants),
                text(copy.participants_toggle).size(13),
                tooltip::Position::Bottom,
            )
            .style(|theme| appearance::card(theme, 8.0)),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
    let title = container(
        row![
            icon(Icon::Chat, 20.0, appearance::MUTED),
            text(format!("# {channel}"))
                .size(17)
                .font(Font {
                    weight: font::Weight::Semibold,
                    ..Font::DEFAULT
                })
                .wrapping(text::Wrapping::None),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .clip(true);
    let call = call_button(copy.place_call, accent, room_ready);
    let toolbar: Element<'_, Message> = if available_width < 390.0 {
        column![
            title,
            container(row![tools, call].spacing(8).align_y(Alignment::Center))
                .center_x(Length::Fill),
        ]
        .spacing(3)
        .into()
    } else {
        row![title, tools, call]
            .align_y(Alignment::Center)
            .spacing(12)
            .into()
    };
    container(toolbar)
        .padding([0, if compact { 10 } else { 18 }])
        .width(Length::Fill)
        .center_y(navigation::HEADER_HEIGHT)
        .style(appearance::workspace)
        .into()
}

fn call_button(
    label: &'static str,
    accent: iced::Color,
    enabled: bool,
) -> Element<'static, Message> {
    let phone = icon(
        Icon::Phone,
        18.0,
        if enabled { accent } else { appearance::MUTED },
    );
    tooltip(
        button(container(phone).center(34))
            .padding(0)
            .style(appearance::toolbar_accent)
            .on_press_maybe(enabled.then_some(Message::ChooseCall)),
        text(label).size(13),
        tooltip::Position::Bottom,
    )
    .style(|theme| appearance::card(theme, 8.0))
    .into()
}

// Borrow identities for the lifetime of a single view. A quoted message may
// be in another channel, and different authors may use the same message ID.
pub(super) fn reply_sources<'a>(
    messages: impl Iterator<Item = &'a RoomMessage>,
) -> HashMap<(&'a str, &'a str), &'a RoomMessage> {
    messages
        .map(|message| ((message.author_id.as_str(), message.id.as_str()), message))
        .collect()
}

fn timeline<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    room_ready: bool,
) -> Element<'_, Message> {
    let selected = state.drafts.channel();
    let rows = state.timeline.rows(&state.messages);
    let mut messages = rows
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
    let spacer = match density {
        ChatDensity::Comfortable => 10.0,
        ChatDensity::Compact => 4.0,
    };
    let mut entries = column![]
        .spacing(spacer + density.message_gap())
        .padding([18, CONVERSATION_GUTTER])
        .width(Length::Fill);
    if messages.peek().is_none() {
        entries = entries.push(
            text(state.copy.no_messages)
                .size(15)
                .color(appearance::MUTED),
        );
    }
    let mut originals = None;
    for entry in messages {
        let original = entry.message.reply_to.as_ref().and_then(|target| {
            let by_identity =
                originals.get_or_insert_with(|| reply_sources(rows.iter().map(|row| &row.message)));
            by_identity
                .get(&(target.author_id.as_str(), target.message_id.as_str()))
                .copied()
                .or_else(|| state.chat_actions.original(target))
        });
        entries = entries.push(
            container(timeline_entry(state, entry, original, room_ready, density))
                .id(entry.widget_id.clone())
                .width(Length::Fill),
        );
    }
    scrollable(conversation(entries))
        .style(appearance::fields::scrollable)
        .id(super::timeline::scroll_id())
        .on_scroll(Message::TimelineScroll)
        .anchor_bottom()
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn timeline_entry<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    entry: &'a TimelineEntry,
    original: Option<&'a RoomMessage>,
    room_ready: bool,
    density: ChatDensity,
) -> Element<'a, Message> {
    let copy = state.copy;
    let message = &entry.message;
    let can_act = room_ready && !state.sending;
    let mut title = row![
        text(&message.author)
            .size(15)
            .wrapping(text::Wrapping::WordOrGlyph)
            .font(Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            })
    ]
    .align_y(Alignment::Center)
    .spacing(8);
    if let Some(time) = entry.time.as_deref() {
        title = title.push(text(time).size(12).color(appearance::MUTED));
    }
    if message.edited {
        title = title.push(
            text(crate::localization::tr!(message_edited))
                .size(12)
                .color(appearance::MUTED),
        );
    }
    if state.chat_actions.personally_pinned(message) {
        title = title.push(tooltip(
            icon(Icon::Pin, 12.0, appearance::MUTED),
            text(copy.chat_actions.mine).size(12),
            tooltip::Position::Top,
        ));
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
        let loading = original.is_none() && !state.chat_actions.reference_known(target);
        details = details.push(
            chat_actions::reply_quote(original, copy.chat_actions, loading)
                .map(Message::ChatActions),
        );
    }
    if message.deleted {
        details = details.push(text(copy.message_deleted).size(15).color(appearance::MUTED));
    } else {
        let show_caption = if let Some(media) = &message.media_payload {
            !message.text.is_empty()
                && !campfire_application::chat::is_legacy_fallback(
                    &message.text,
                    media.kind(),
                    media.name(),
                )
        } else {
            !message.text.is_empty() || message.media.is_some()
        };
        if show_caption {
            details = details.push(
                match display_text(
                    &message.text,
                    message.media.as_ref(),
                    copy.chat_actions.media_caption,
                ) {
                    Cow::Borrowed(body) => {
                        entry.body.view(body, &state.chat_web).map(Message::ChatWeb)
                    }
                    Cow::Owned(caption) => text(caption)
                        .size(15)
                        .line_height(1.42)
                        .wrapping(text::Wrapping::WordOrGlyph)
                        .into(),
                },
            );
        }
        if let (Some(room), Some(media)) = (&state.room, &message.media_payload) {
            details = details.push(
                state
                    .chat_media
                    .inline(room.session_id, media)
                    .map(Message::ChatMedia),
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
        if let Some(reactions) =
            state
                .reactions
                .view(message, room_ready, &state.members, &state.contacts)
        {
            details = details.push(reactions.map(Message::Reactions));
        }
    }
    let highlight = !message.own && !message.deleted && entry.body.mentions_local;
    let mut entry = row![].spacing(12);
    if density == ChatDensity::Comfortable {
        let image = if message.own {
            state.account_avatar.as_ref()
        } else {
            state.member_avatars.get(&message.author_id).or_else(|| {
                state.contacts.room_avatar(&message.author_id).filter(|_| {
                    state
                        .members
                        .find(&message.author_id)
                        .is_none_or(|peer| peer.advertises_avatar)
                })
            })
        };
        entry = entry.push(avatar(&message.author_id, &message.author, image, 34.0));
    }
    let entry = entry.push(details).width(Length::Fill);
    let content = if highlight {
        container(entry)
            .padding(5)
            .style(|theme: &iced::Theme| container::Style {
                background: Some(
                    iced::Color {
                        a: 0.10,
                        ..theme.palette().primary
                    }
                    .into(),
                ),
                border: iced::border::rounded(5),
                ..Default::default()
            })
            .into()
    } else {
        entry.into()
    };
    if !message.deleted && state.transition.is_none() {
        context_menu::trigger(content, iced::mouse::Button::Right, move |anchor| {
            Message::ChatActions(chat_actions::Message::OpenMenu {
                target: message.into(),
                anchor,
            })
        })
    } else {
        content
    }
}

fn composer<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    room_ready: bool,
) -> Element<'_, Message> {
    let copy = state.copy;
    let can_send = state.can_send();
    let editable = state.can_edit_composer();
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
        chat_mentions::composer_input(
            state.drafts.content(),
            placeholder,
            room_ready && !state.sending,
            can_send,
        ),
        tooltip(
            button(text("@").size(17).color(if state.chat_mentions.is_open() {
                state.settings.theme().palette().primary
            } else {
                appearance::MUTED
            }))
            .style(appearance::link)
            .padding(7)
            .on_press_maybe(
                (editable && !state.members.is_empty())
                    .then_some(Message::ChatMentions(chat_mentions::Message::Toggle))
            ),
            text(crate::localization::tr!(mention_a_member)).size(13),
            tooltip::Position::Top,
        )
        .style(|theme| appearance::card(theme, 6.0)),
        icon_button(
            Icon::Emoji,
            if state.chat_media.is_open() {
                state.settings.theme().palette().primary
            } else {
                appearance::MUTED
            },
            crate::localization::tr!(stickers_and_emoji),
            editable.then_some(Message::ChatMedia(chat_media::Message::Toggle)),
        ),
        tooltip(
            button(icon(
                Icon::Send,
                18.0,
                if can_send {
                    appearance::ACCENT_INK
                } else {
                    appearance::MUTED
                },
            ))
            .padding(7)
            .style(if can_send {
                appearance::accent
            } else {
                appearance::link
            })
            .on_press_maybe(can_send.then_some(Message::Send)),
            text(copy.send).size(13),
            tooltip::Position::Top,
        )
        .style(|theme| appearance::card(theme, 6.0)),
    ]
    .spacing(7)
    .align_y(Alignment::Center);
    let accessories = [
        state
            .chat_actions
            .reply_banner(copy.chat_actions, room_ready && !state.sending)
            .map(|reply| reply.map(Message::ChatActions)),
        state
            .chat_media
            .selection(editable)
            .map(|media| media.map(Message::ChatMedia)),
        state.chat_media.picker(editable).map(|picker| {
            container(picker.map(Message::ChatMedia))
                .align_right(Length::Fill)
                .into()
        }),
        editable
            .then(|| state.chat_mentions.view(&state.members))
            .flatten()
            .map(|picker| {
                container(picker.map(Message::ChatMentions))
                    .align_right(Length::Fill)
                    .into()
            }),
    ];
    let gap = if accessories.iter().any(Option::is_some) {
        8
    } else {
        0
    };
    conversation(
        column![
            iced::widget::column(accessories.into_iter().flatten()).spacing(8),
            container(input)
                .width(Length::Fill)
                .padding([6, 8])
                .style(appearance::composer_well),
        ]
        .spacing(gap)
        .padding(Padding::from([0, CONVERSATION_GUTTER]).top(4).bottom(20)),
    )
}

fn conversation<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(
        container(content)
            .width(Length::Fill)
            .max_width(CONVERSATION_WIDTH),
    )
    .center_x(Length::Fill)
    .into()
}

fn participants<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    room: &'a RoomInfo,
    room_ready: bool,
) -> Element<'a, Message> {
    let copy = state.copy;
    let mut members = column![].spacing(14);
    for member in state.members.iter() {
        let mut item = row![
            avatar(
                &member.id,
                &member.name,
                state.member_avatars.get(&member.id),
                32.0
            ),
            column![
                tooltip(
                    button(appearance::single_line(member.name.as_str(), 15.0))
                        .padding(0)
                        .style(appearance::link)
                        .on_press_maybe(
                            room_ready.then(|| Message::OpenProfileCard(Some(member.id.clone())))
                        ),
                    text(&member.name).size(14),
                    tooltip::Position::Left,
                ),
                text(copy.settings.status.mode(member.presence.mode))
                    .size(12)
                    .color(appearance::presence_color(member.presence.mode)),
            ]
            .extend(member.presence.activity.as_deref().map(|title| {
                text((copy.settings.game_activity.playing)(title))
                    .size(12)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                    .into()
            }))
            .extend((!member.presence.status.is_empty()).then(|| {
                text(&member.presence.status)
                    .size(12)
                    .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                    .into()
            }))
            .extend(
                (if member.sharing {
                    Some(crate::localization::tr!(profile_sharing_screen))
                } else if member.voice_channel.is_some() && member.voice_activity.muted {
                    Some(crate::localization::tr!(profile_muted))
                } else {
                    None
                })
                .map(|activity| text(activity)
                    .size(11)
                    .color(if member.sharing {
                        appearance::ONLINE
                    } else {
                        appearance::MUTED
                    })
                    .into())
            )
            .extend(
                state
                    .quality
                    .connections
                    .iter()
                    .find(|connection| connection.peer == member.id)
                    .map(|connection| {
                        let (loss, color) = super::quality::loss_text(connection.network);
                        tooltip(
                            text(super::quality::connection_text(connection.network))
                                .size(11)
                                .color(color),
                            text(loss).size(12),
                            tooltip::Position::Left,
                        )
                        .into()
                    })
            )
            .spacing(3)
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(10)
        .align_y(Alignment::Start);
        if member.can_add_friend {
            let control = button(icon(Icon::Invite, 17.0, appearance::MUTED))
                .style(appearance::link)
                .padding(6);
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
        if room_ready {
            members = members.push(
                iced::widget::mouse_area(item)
                    .on_right_press(Message::OpenProfileCard(Some(member.id.clone()))),
            );
        } else {
            members = members.push(item);
        }
    }
    let title = container(
        text((copy.members)(state.members.len()))
            .size(13)
            .font(Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            }),
    )
    .padding([0, 16])
    .center_y(navigation::HEADER_HEIGHT);
    let mut header = row![title]
        .width(Length::Fill)
        .height(navigation::HEADER_HEIGHT);
    if state.settings.interface_preferences().appearance.theme == ThemeChoice::NewYear {
        header = header.push(
            container(appearance::new_year::corner(state.animation_clock()))
                .align_right(Length::Fill)
                .clip(true),
        );
    }
    let content = column![
        header,
        rule::horizontal(1).style(appearance::rule_style),
        container(
            scrollable(members)
                .direction(iced::widget::scrollable::Direction::Vertical(
                    appearance::fields::sidebar_scrollbar()
                ))
                .height(Length::Fill)
                .style(appearance::fields::scrollable),
        )
        .padding([16, 14])
        .height(Length::Fill)
    ];
    container(content)
        .width(state.members_width())
        .height(Length::Fill)
        .style(appearance::sidebar)
        .into()
}

fn error_notice<'a>(message: impl iced::widget::text::IntoFragment<'a>) -> Element<'a, Message> {
    conversation(
        container(text(message).size(14).color(appearance::DANGER))
            .width(Length::Fill)
            .padding([5, CONVERSATION_GUTTER]),
    )
}
