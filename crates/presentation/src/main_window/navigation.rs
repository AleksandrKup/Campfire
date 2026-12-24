//! Room rail, channel list and local account controls.

use super::{MainWindow, Message, appearance, channel_index, contacts, room_entry, settings};
use appearance::{Icon, MUTED, ONLINE, TEXT};
use campfire_application::{
    profile::preferences::{RoomFilter, ThemeChoice},
    room::{RoomWorkspace, TextChannel, VoiceChannel, VoiceRequest, library::Request},
};
use iced::{
    Alignment, Color, Element, Font, Length, font,
    widget::{
        Space, button, column, container, row, rule, scrollable, text, text::Wrapping, text_input,
        tooltip,
    },
};
use std::time::Duration;

pub(super) const RAIL_WIDTH: f32 = 64.0;
pub(super) const DIVIDER_WIDTH: f32 = 1.0;
pub(super) const HEADER_HEIGHT: f32 = 58.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    Room,
    Library,
    Status,
}

pub(super) fn separator<'a>() -> Element<'a, Message> {
    container(Space::new())
        .width(DIVIDER_WIDTH)
        .height(Length::Fill)
        .style(|theme| appearance::panel(appearance::divider(theme)))
        .into()
}

pub(super) fn room_rail<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Element<'_, Message> {
    let available = state.can_change_room() && state.room_input_available();
    let mut rooms = column![].spacing(8).align_x(Alignment::Center);
    let visible = visible_rooms(&state.saved, &state.library, "");
    let room_count = visible.len();
    for room in visible {
        let selected = state
            .room
            .as_ref()
            .is_some_and(|active| active.id == room.id);
        let initial = room.title.chars().next().map_or_else(
            || "?".into(),
            |character| character.to_uppercase().collect::<String>(),
        );
        let unread = state.unread.get(&room.id).map_or(0, |room| room.total());
        let tile = button(
            container(text(initial).size(17).font(Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            }))
            .center(40)
            .style(move |_| {
                appearance::rounded(
                    if unread > 0 && !selected {
                        Color::from_rgba(0.94, 0.53, 0.25, 0.18)
                    } else {
                        Color::TRANSPARENT
                    },
                    8.0,
                )
            }),
        )
        .padding(0)
        .style(if selected {
            appearance::navigation_selection
        } else {
            appearance::quiet
        })
        .on_press_maybe((available && !selected).then(|| Message::OpenSaved(room.id.clone())));
        rooms = rooms.push(
            tooltip(
                tile,
                text(unread_label(&room.title, unread)).size(13),
                tooltip::Position::Right,
            )
            .delay(Duration::from_millis(350))
            .gap(6)
            .style(|theme| appearance::card(theme, 8.0)),
        );
    }
    rooms = rooms.push(appearance::icon_button(
        Icon::Plus,
        TEXT,
        state.copy.room_entry.add_room,
        available.then_some(Message::RoomEntry(room_entry::Message::Open)),
    ));
    let controls = column![
        container(appearance::brand())
            .center_x(Length::Fill)
            .center_y(HEADER_HEIGHT),
        rule::horizontal(1).style(appearance::rule_style),
        container(
            scrollable(rooms)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(appearance::fields::scrollable)
        )
        .padding([12, 8])
        .height(Length::Fill),
    ];
    let controls = if state.settings.interface_preferences().appearance.theme
        == ThemeChoice::NewYear
        && appearance::new_year::fits_below_rooms(
            state.window_height / state.settings.interface_preferences().scale.factor()
                - HEADER_HEIGHT
                - DIVIDER_WIDTH,
            room_count,
        ) {
        iced::widget::stack![
            controls,
            // The rail above the tree is free of interactive controls here.
            container(appearance::new_year::over_tree(state.decoration_clock()))
                .height(Length::Fill)
                .width(Length::Fill)
                .padding(
                    iced::Padding::new(0.)
                        .top(
                            HEADER_HEIGHT
                                + DIVIDER_WIDTH
                                + appearance::new_year::rooms_height(room_count)
                        )
                        .bottom(appearance::new_year::TREE_HEIGHT)
                ),
            container(appearance::new_year::spruce(state.decoration_clock()))
                .align_bottom(Length::Fill)
                .width(Length::Fill),
        ]
        .into()
    } else {
        Element::from(controls)
    };
    container(controls)
        .width(RAIL_WIDTH)
        .height(Length::Fill)
        .style(appearance::rail)
        .into()
}

pub(super) fn sidebar<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Element<'_, Message> {
    let copy = state.copy;
    let input = state.room_input_available();
    let room = state.room.as_ref();
    let title = room.map_or(copy.rooms, |room| room.title.as_str());
    let friends = match state.contacts.incoming_request_count() {
        0 => text(copy.contacts.friends).size(15),
        count => text(format!("{} · {count}", copy.contacts.friends)).size(15),
    };
    let header = container(
        row![
            tooltip(
                container(
                    text(title)
                        .size(16)
                        .font(Font {
                            weight: font::Weight::Semibold,
                            ..Font::DEFAULT
                        })
                        .wrapping(Wrapping::None)
                )
                .width(Length::Fill)
                .clip(true),
                text(title).size(13),
                tooltip::Position::Bottom
            )
            .delay(Duration::from_millis(450))
            .style(|theme| appearance::card(theme, 8.0)),
            appearance::icon_button(
                Icon::Search,
                MUTED,
                copy.rooms,
                input.then_some(Message::ToggleMenu(Menu::Library)),
            ),
            appearance::icon_button(
                Icon::More,
                MUTED,
                copy.room_menu,
                (input && room.is_some()).then_some(Message::ToggleMenu(Menu::Room)),
            ),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([0, 16])
    .width(Length::Fill)
    .center_y(HEADER_HEIGHT);
    let mut main = column![].width(Length::Fill);
    if state.menu == Some(Menu::Library) {
        main = main.push(room_library(state));
    }
    if state.menu == Some(Menu::Room)
        && let Some(room) = room
    {
        main = main.push(
            container(
                column![
                    menu_item(
                        copy.copy_invite,
                        room.invitation.as_ref().map(|_| Message::CopyInvitation)
                    ),
                    menu_item(
                        crate::localization::tr!(room_invitation_menu),
                        state.room_management.snapshot.as_ref().map(|_| {
                            Message::RoomManagement(super::room_management::Action::Open)
                        })
                    ),
                    rule::horizontal(1).style(appearance::rule_style),
                    menu_item(
                        crate::localization::tr!(room_quality_title),
                        Some(Message::OpenQuality)
                    ),
                    rule::horizontal(1).style(appearance::rule_style),
                    menu_item(
                        copy.leave,
                        state.can_change_room().then_some(Message::Leave),
                    ),
                    button(text(copy.library.leave_and_remove_room).size(14))
                        .padding([8, 10])
                        .width(Length::Fill)
                        .style(appearance::danger)
                        .on_press_maybe(
                            (!room.private_call && state.can_change_room())
                                .then(|| Message::Library(Request::RemoveRoom(room.id.clone())))
                        ),
                ]
                .padding(4),
            )
            .style(|theme| appearance::card(theme, 9.0)),
        );
    }
    main = main.push(
        column![
            navigation_item(
                Icon::Friends,
                friends,
                input.then_some(Message::Contacts(contacts::Message::Open))
            ),
            navigation_item(
                Icon::Search,
                text(copy.history_search.all_rooms)
                    .size(13)
                    .wrapping(Wrapping::None),
                input.then_some(Message::OpenHistory { all_rooms: true }),
            ),
        ]
        .spacing(2)
        .padding(iced::Padding::new(0.0).bottom(18)),
    );
    let channels = if room.is_some() {
        channels(state)
    } else {
        column![]
    };
    main = main.push(
        scrollable(channels)
            .direction(iced::widget::scrollable::Direction::Vertical(
                appearance::fields::sidebar_scrollbar(),
            ))
            .style(appearance::fields::scrollable)
            .height(Length::Fill)
            .width(Length::Fill),
    );
    let mut body = iced::widget::stack![container(main).padding(12).height(Length::Fill)];
    if state.settings.interface_preferences().appearance.theme == ThemeChoice::NewYear {
        body = body.push(appearance::new_year::garland(
            state.decoration_clock(),
            // While opening a room the welcome fire is absent, so the lights
            // must schedule redraws even before the room has connected.
            state.room.is_some() || state.opening_room_page(),
        ));
    }
    let controls = column![
        header,
        rule::horizontal(1).style(appearance::rule_style),
        body,
        rule::horizontal(1).style(appearance::rule_style),
        account(state),
    ];
    container(controls)
        .width(state.channels_width())
        .height(Length::Fill)
        .style(appearance::sidebar)
        .into()
}

fn visible_rooms<'a>(
    saved: &'a [super::SavedRoom],
    preferences: &campfire_application::room::library::Preferences,
    query: &str,
) -> Vec<&'a super::SavedRoom> {
    let query = query.trim().to_lowercase();
    let mut rooms: Vec<_> = saved
        .iter()
        .filter(|room| {
            (preferences.room_filter == RoomFilter::All
                || preferences.favorite_rooms.contains(&room.id))
                && room.title.to_lowercase().contains(&query)
        })
        .collect();
    rooms.sort_by_cached_key(|room| {
        (
            !preferences.favorite_rooms.contains(&room.id),
            room.title.to_lowercase(),
            room.id.as_str(),
        )
    });
    rooms
}

fn room_library<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Element<'_, Message> {
    let copy = state.copy.library;
    let available = state.can_change_room() && state.room_input_available();
    let tabs = row([
        (RoomFilter::All, copy.all),
        (RoomFilter::Favorites, copy.favorites),
    ]
    .into_iter()
    .map(|(filter, label)| {
        button(text(label).size(12))
            .style(if state.library.room_filter == filter {
                appearance::selected
            } else {
                appearance::quiet
            })
            .on_press_maybe(
                (available && state.library.room_filter != filter)
                    .then_some(Message::Library(Request::RoomFilter(filter))),
            )
            .into()
    }))
    .spacing(5);
    let mut items = column![].width(Length::Fill).spacing(4);
    let rooms = visible_rooms(&state.saved, &state.library, &state.room_search);
    if rooms.is_empty() {
        items = items.push(text(copy.no_rooms_found).size(12).color(MUTED));
    }
    for room in rooms {
        let favorite = state.library.favorite_rooms.contains(&room.id);
        let unread = state.unread.get(&room.id).map_or(0, |room| room.total());
        let selected = state
            .room
            .as_ref()
            .is_some_and(|active| active.id == room.id);
        items = items.push(
            row![
                button(
                    container(
                        text(unread_label(&room.title, unread))
                            .size(13)
                            .wrapping(Wrapping::None)
                    )
                    .width(Length::Fill)
                    .clip(true)
                )
                .width(Length::Fill)
                .style(if selected {
                    appearance::selected
                } else {
                    appearance::quiet
                })
                .on_press_maybe(
                    (available && !selected).then(|| Message::OpenSaved(room.id.clone()))
                ),
                tooltip(
                    button(text("✓").size(14))
                        .style(appearance::quiet)
                        .on_press_maybe(
                            (available && unread > 0)
                                .then(|| Message::MarkChatRead(room.id.clone(), None))
                        ),
                    text(crate::localization::tr!(chat_mark_read)),
                    tooltip::Position::Right,
                ),
                tooltip(
                    button(text(if favorite { "★" } else { "☆" }).size(15))
                        .style(appearance::quiet)
                        .on_press_maybe(available.then(|| Message::Library(
                            Request::ToggleRoomFavorite(room.id.clone())
                        ))),
                    text(if favorite {
                        copy.remove_favorite
                    } else {
                        copy.add_favorite
                    }),
                    tooltip::Position::Right,
                ),
                tooltip(
                    button(text("×").size(15))
                        .style(appearance::quiet)
                        .on_press_maybe(
                            available
                                .then(|| Message::Library(Request::RemoveRoom(room.id.clone())))
                        ),
                    text(if selected {
                        copy.leave_and_remove_room
                    } else {
                        copy.remove_room
                    }),
                    tooltip::Position::Right,
                ),
            ]
            .align_y(Alignment::Center),
        );
    }
    container(
        column![
            tabs,
            text_input(copy.find_room, &state.room_search)
                .on_input(Message::RoomSearch)
                .size(13),
            scrollable(items)
                .style(appearance::fields::scrollable)
                .height(Length::Shrink),
        ]
        .spacing(6),
    )
    .max_height(240)
    .padding(6)
    .width(Length::Fill)
    .style(|theme| appearance::card(theme, 9.0))
    .into()
}

fn menu_item(label: &'static str, action: Option<Message>) -> Element<'static, Message> {
    button(text(label).size(14))
        .padding([8, 10])
        .width(Length::Fill)
        .style(appearance::link)
        .on_press_maybe(action)
        .into()
}

fn navigation_item<'a>(
    kind: Icon,
    label: iced::widget::Text<'a>,
    action: Option<Message>,
) -> Element<'a, Message> {
    button(
        row![appearance::icon(kind, 18.0, MUTED), label]
            .align_y(Alignment::Center)
            .spacing(9),
    )
    .width(Length::Fill)
    .padding([8, 8])
    .style(appearance::link)
    .on_press_maybe(action)
    .into()
}

fn channels<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> iced::widget::Column<'_, Message> {
    let available = state.room_input_available() && state.transition.is_none();
    let mut channels = column![
        container(
            text(state.copy.channel_list)
                .size(12)
                .font(Font {
                    weight: font::Weight::Semibold,
                    ..Font::DEFAULT
                })
                .color(MUTED)
        )
        .padding([4, 8])
    ]
    .spacing(2);
    let accent = state.settings.theme().palette().primary;
    let unread = state
        .room
        .as_ref()
        .and_then(|room| state.unread.get(&room.id));
    for channel in TextChannel::ALL {
        let active = !state.call_panel.voice_page && channel == state.drafts.channel();
        let count = unread.map_or(0, |room| room.channel(channel).count);
        let color = if active { accent } else { MUTED };
        channels = channels.push(channel_button(
            container(text("#").size(15).color(color))
                .center_x(17)
                .into(),
            unread_label(state.copy.channels[channel_index(channel)], count),
            active,
            accent,
            (available && !state.sending && !active).then_some(Message::Channel(channel)),
        ));
    }
    channels = channels.push(Space::new().height(5));
    for (channel, label) in VoiceChannel::ALL.into_iter().zip(state.copy.voice.channels) {
        let members: Vec<_> = state
            .members
            .iter()
            .filter(|member| member.voice_channel == Some(channel))
            .collect();
        let channel_label = if members.is_empty() {
            label.into()
        } else {
            format!("{label} ({})", members.len())
        };
        let active = state.voice.channel == Some(channel)
            || (state.call_panel.voice_page && state.selected_voice_channel() == channel);
        channels = channels.push(channel_button(
            appearance::icon(Icon::Headphones, 17.0, if active { accent } else { MUTED }),
            channel_label.into(),
            active,
            accent,
            (available && !state.voice_pending)
                .then_some(Message::Voice(VoiceRequest::Join(channel))),
        ));
        if !members.is_empty() {
            let mut list = column![].spacing(4);
            for member in members {
                let avatar = appearance::avatar(
                    &member.id,
                    &member.name,
                    state.member_avatars.get(&member.id),
                    20.0,
                );
                let badge =
                    container(avatar)
                        .padding(2)
                        .style(move |_| iced::widget::container::Style {
                            border: iced::Border {
                                color: if member.voice_activity.speaking {
                                    ONLINE
                                } else {
                                    Color::TRANSPARENT
                                },
                                width: 1.5,
                                radius: 12.0.into(),
                            },
                            ..Default::default()
                        });
                let identity = row![
                    badge,
                    button(
                        container(text(&member.name).size(12).wrapping(Wrapping::None))
                            .width(Length::Fill)
                            .clip(true)
                    )
                    .padding(0)
                    .width(Length::Fill)
                    .style(appearance::link)
                    .on_press_maybe(
                        available.then(|| Message::OpenProfileCard(Some(member.id.clone())))
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                list = list.push(
                    iced::widget::mouse_area(identity)
                        .on_right_press(Message::OpenProfileCard(Some(member.id.clone()))),
                );
            }
            channels = channels.push(list.padding(iced::Padding::new(0.0).left(28).bottom(4)));
        }
    }
    channels
}

fn unread_label(title: &str, count: u64) -> std::borrow::Cow<'_, str> {
    match count {
        0 => title.into(),
        1..=99 => format!("{title} · {count}").into(),
        _ => format!("{title} · 99+").into(),
    }
}

fn channel_button(
    symbol: Element<'static, Message>,
    label: std::borrow::Cow<'static, str>,
    active: bool,
    accent: Color,
    action: Option<Message>,
) -> Element<'static, Message> {
    button(
        row![
            container(Space::new())
                .width(3)
                .height(16)
                .style(move |_| appearance::rounded(
                    if active { accent } else { Color::TRANSPARENT },
                    1.5
                )),
            symbol,
            text(label).size(14)
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([7, 6])
    .style(if active {
        appearance::navigation_selection
    } else {
        appearance::link
    })
    .on_press_maybe(action)
    .into()
}

fn account<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Element<'_, Message> {
    let copy = state.copy;
    let name = state.settings.profile_name();
    let name = if name.is_empty() {
        copy.settings.profile
    } else {
        name
    };
    let input = state.room_input_available();
    let can_control_voice = input
        && state.voice.channel.is_some()
        && !state.voice_pending
        && state.transition.is_none();
    let voice = state.voice;
    let (mode, custom_status, available) = state.settings.quick_status();
    use campfire_application::profile::status::Mode;
    let status_color = appearance::presence_color(mode);
    let controls = row![
        appearance::icon_button(
            if voice.muted { Icon::MicOff } else { Icon::Mic },
            voice_color(voice.muted),
            copy.voice.microphone,
            can_control_voice.then_some(Message::Voice(VoiceRequest::SetMuted(!voice.muted))),
        ),
        appearance::icon_button(
            if voice.deafened {
                Icon::AudioOff
            } else {
                Icon::Headphones
            },
            voice_color(voice.deafened),
            copy.voice.sound,
            can_control_voice.then_some(Message::Voice(VoiceRequest::SetDeafened(!voice.deafened))),
        ),
        appearance::icon_button(
            Icon::Settings,
            MUTED,
            copy.settings_menu,
            input.then_some(Message::Settings(settings::Message::Open(
                settings::Screen::Profile
            ))),
        ),
    ]
    .spacing(8);
    let mut dock = column![
        row![
            appearance::avatar(name, name, state.account_avatar.as_ref(), 32.0),
            column![
                button(
                    text(name)
                        .size(14)
                        .font(Font {
                            weight: font::Weight::Semibold,
                            ..Font::DEFAULT
                        })
                        .wrapping(Wrapping::WordOrGlyph)
                )
                .padding(0)
                .style(appearance::quiet)
                .on_press_maybe(input.then_some(Message::OpenProfileCard(None))),
                button(
                    text(state.settings.profile_status())
                        .size(12)
                        .color(status_color)
                )
                .padding(0)
                .style(appearance::quiet)
                .on_press_maybe(input.then_some(Message::ToggleMenu(Menu::Status)))
            ]
            .spacing(4)
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        controls,
    ]
    .spacing(8);
    if state.menu == Some(Menu::Status) {
        let mut choices = column![].spacing(3);
        for choice in Mode::ALL {
            choices = choices.push(
                button(text(copy.settings.status.mode(choice)).size(13))
                    .width(Length::Fill)
                    .style(if choice == mode {
                        appearance::selected
                    } else {
                        appearance::quiet
                    })
                    .on_press_maybe(
                        (choice != mode && available)
                            .then_some(Message::Settings(settings::Message::QuickStatus(choice))),
                    ),
            );
        }
        if !custom_status.is_empty() {
            choices = choices.push(
                text(custom_status)
                    .size(12)
                    .color(MUTED)
                    .wrapping(Wrapping::WordOrGlyph),
            );
        }
        choices = choices.push(rule::horizontal(1).style(appearance::rule_style));
        choices = choices.push(menu_item(
            crate::localization::tr!(quick_edit_status),
            Some(Message::Settings(settings::Message::Open(
                settings::Screen::Profile,
            ))),
        ));
        dock = dock.push(
            container(choices)
                .width(Length::Fill)
                .padding(5)
                .style(|theme| appearance::card(theme, 8.0)),
        );
    }
    container(dock)
        .padding([12, 16])
        .width(Length::Fill)
        .clip(true)
        .into()
}

fn voice_color(disabled: bool) -> Color {
    if disabled { MUTED } else { TEXT }
}
