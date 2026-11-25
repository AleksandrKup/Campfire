//! Room rail, channel list and local account controls.

use super::{MainWindow, Message, appearance, channel_index, contacts, room_entry, settings};
use appearance::{ACCENT, BORDER, Icon, MUTED, ONLINE, RAIL, SIDEBAR, SURFACE, TEXT};
use campfire_application::room::{RoomWorkspace, TextChannel, VoiceChannel, VoiceRequest};
use iced::{
    Alignment, Color, Element, Length, Subscription, border,
    keyboard::{Event, Key, key::Named},
    widget::{Space, button, column, container, row, scrollable, text, text::Wrapping, tooltip},
};
use std::time::Duration;

pub(super) const RAIL_WIDTH: f32 = 63.0;
pub(super) const SIDEBAR_WIDTH: f32 = 249.0;
pub(super) const DIVIDER_WIDTH: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Menu {
    Room,
    Account,
}

pub(super) fn shortcuts() -> Subscription<Message> {
    iced::event::listen_with(|event, _, _| match event {
        iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Named(Named::Escape),
            repeat: false,
            ..
        }) => Some(Message::DismissMenu),
        _ => None,
    })
}

pub(super) fn separator<'a>() -> Element<'a, Message> {
    container(Space::new())
        .width(DIVIDER_WIDTH)
        .height(Length::Fill)
        .style(|_| appearance::panel(BORDER))
        .into()
}

pub(super) fn room_rail<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Element<'_, Message> {
    let available = state.can_change_room() && state.room_input_available();
    let mut rooms = column![].spacing(8).align_x(Alignment::Center);
    for (index, room) in state.saved.iter().enumerate() {
        let selected = state
            .room
            .as_ref()
            .is_some_and(|active| active.id == room.id);
        let initial = room.title.chars().next().map_or_else(
            || "?".into(),
            |character| character.to_uppercase().collect::<String>(),
        );
        let tile = button(container(text(initial).size(19)).center(46))
            .padding(0)
            .style(move |theme, status| {
                if selected {
                    button::Style {
                        background: Some(ACCENT.into()),
                        text_color: RAIL,
                        border: border::rounded(12),
                        ..button::Style::default()
                    }
                } else {
                    button::Style {
                        border: border::rounded(12),
                        ..appearance::quiet(theme, status)
                    }
                }
            })
            .on_press_maybe((available && !selected).then_some(Message::OpenSaved(index)));
        rooms = rooms.push(
            tooltip(tile, text(&room.title).size(13), tooltip::Position::Right)
                .delay(Duration::from_millis(350))
                .gap(5)
                .style(|_| appearance::rounded(SURFACE, 6.0)),
        );
    }
    rooms = rooms.push(appearance::icon_button(
        Icon::Plus,
        TEXT,
        state.copy.room_entry.add_room,
        available.then_some(Message::RoomEntry(room_entry::Message::Open)),
    ));
    container(
        column![
            appearance::brand(),
            container(Space::new())
                .width(46)
                .height(1)
                .style(|_| appearance::panel(BORDER)),
            scrollable(rooms).width(Length::Fill).height(Length::Fill),
        ]
        .align_x(Alignment::Center)
        .spacing(10)
        .padding([13, 8]),
    )
    .width(RAIL_WIDTH)
    .height(Length::Fill)
    .style(|_| appearance::panel(RAIL))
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
    let mut main = column![
        row![
            container(text(title).size(16))
                .center_x(Length::Fill)
                .clip(true),
            appearance::icon_button(
                Icon::More,
                MUTED,
                copy.room_menu,
                (input && room.is_some()).then_some(Message::ToggleMenu(Menu::Room)),
            ),
        ]
        .height(55)
        .align_y(Alignment::Center),
    ]
    .width(Length::Fill);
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
                    button(text(copy.leave).size(14))
                        .padding([8, 10])
                        .width(Length::Fill)
                        .style(appearance::danger)
                        .on_press_maybe(state.can_change_room().then_some(Message::Leave)),
                ]
                .padding(4),
            )
            .style(|_| appearance::rounded(SURFACE, 9.0)),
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
                    .size(14)
                    .wrapping(Wrapping::None),
                input.then_some(Message::OpenHistory { all_rooms: true }),
            ),
        ]
        .spacing(2)
        .padding(iced::Padding::new(0.0).top(8).bottom(16)),
    );
    let channels = if room.is_some() {
        channels(state)
    } else {
        column![]
    };
    main = main.push(
        scrollable(channels)
            .height(Length::Fill)
            .width(Length::Fill),
    );
    if state.menu == Some(Menu::Account) {
        main = main.push(
            container(
                column![
                    menu_item(
                        copy.settings.profile,
                        Some(Message::Settings(settings::Message::Open(
                            settings::Screen::Profile
                        )))
                    ),
                    menu_item(
                        copy.settings.build.title,
                        Some(Message::Settings(settings::Message::Open(
                            settings::Screen::BuildInformation
                        )))
                    ),
                    menu_item(
                        copy.settings.licenses.title,
                        Some(Message::Settings(settings::Message::Open(
                            settings::Screen::Licenses
                        )))
                    ),
                ]
                .padding(4),
            )
            .style(|_| appearance::rounded(SURFACE, 9.0)),
        );
    }
    main = main.push(account(state));
    container(main)
        .width(SIDEBAR_WIDTH)
        .height(Length::Fill)
        .padding(iced::Padding::new(12.0).top(2))
        .style(|_| appearance::panel(SIDEBAR))
        .into()
}

fn menu_item(label: &'static str, action: Option<Message>) -> Element<'static, Message> {
    button(text(label).size(14))
        .padding([8, 10])
        .width(Length::Fill)
        .style(appearance::quiet)
        .on_press_maybe(action)
        .into()
}

fn navigation_item<'a>(
    kind: Icon,
    label: iced::widget::Text<'a>,
    action: Option<Message>,
) -> Element<'a, Message> {
    button(
        row![appearance::icon(kind, 19.0, MUTED), label]
            .align_y(Alignment::Center)
            .spacing(9),
    )
    .width(Length::Fill)
    .padding([8, 9])
    .style(appearance::muted)
    .on_press_maybe(action)
    .into()
}

fn channels<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> iced::widget::Column<'_, Message> {
    let available = state.room_input_available() && state.transition.is_none();
    let mut channels = column![text(state.copy.channel_list).size(12).color(MUTED)].spacing(3);
    for channel in TextChannel::ALL {
        let active = channel == state.drafts.channel();
        let color = if active { TEXT } else { MUTED };
        channels = channels.push(channel_button(
            container(text("#").size(16).color(color))
                .center_x(17)
                .into(),
            state.copy.channels[channel_index(channel)],
            active,
            (available && !state.sending && !active).then_some(Message::Channel(channel)),
        ));
    }
    for (channel, label) in VoiceChannel::ALL.into_iter().zip(state.copy.voice.channels) {
        let active = state.voice.channel == Some(channel);
        channels = channels.push(channel_button(
            appearance::icon(Icon::Headphones, 17.0, if active { ACCENT } else { MUTED }),
            label,
            active,
            (available && !state.voice_pending && !active)
                .then_some(Message::Voice(VoiceRequest::Join(channel))),
        ));
    }
    channels
}

fn channel_button(
    symbol: Element<'static, Message>,
    label: &'static str,
    active: bool,
    action: Option<Message>,
) -> Element<'static, Message> {
    button(
        row![symbol, text(label).size(15)]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 9])
    .style(if active {
        appearance::selected
    } else {
        appearance::muted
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
            input.then_some(Message::ToggleMenu(Menu::Account)),
        ),
    ]
    .spacing(8);
    container(
        column![
            row![
                appearance::avatar(name, name, state.account_avatar.as_ref(), 32.0),
                column![
                    text(name).size(15),
                    text(copy.online).size(12).color(ONLINE)
                ]
                .spacing(4),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            controls,
        ]
        .spacing(8),
    )
    .padding([9, 12])
    .width(Length::Fill)
    .clip(true)
    .style(|_| appearance::rounded(SURFACE, 13.0))
    .into()
}

fn voice_color(disabled: bool) -> Color {
    if disabled { MUTED } else { TEXT }
}
