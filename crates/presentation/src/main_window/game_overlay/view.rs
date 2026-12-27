use super::Action;
use crate::main_window::{MainWindow, Message, appearance};
use campfire_application::{contacts::RoomParticipant, room::VoiceChannel};
use iced::{
    Alignment, Element, Length,
    widget::{Column, column, container, mouse_area, row, rule, text},
    window,
};

fn speaking(member: &RoomParticipant) -> bool {
    member.voice_activity.speaking
        && !member.voice_activity.muted
        && !member.voice_activity.deafened
}

pub(in crate::main_window) fn view<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    id: window::Id,
) -> Element<'_, Message> {
    let overlay = &state.overlay;
    let copy = state.copy.overlay;
    let theme = state.settings.theme();
    let channel = state.voice.channel;
    let font_size = overlay.preferences.font_size;
    let heading = match (state.room.as_ref(), channel) {
        (Some(room), Some(channel)) => {
            let index = match channel {
                VoiceChannel::General => 0,
                VoiceChannel::Games => 1,
                VoiceChannel::Chill => 2,
            };
            format!("{} / {}", room.title, copy.channels[index])
        }
        _ => copy.preview_title.into(),
    };
    let title = container(
        text(heading)
            .size(font_size)
            .wrapping(text::Wrapping::None)
            .color(theme.palette().text),
    )
    .width(Length::Fill)
    .height(font_size + 8.0);
    let mut content = column![
        mouse_area(title).on_press(Message::Overlay(Action::Drag(id))),
        text((copy.microphone_sound)(
            state.voice.muted,
            state.voice.deafened
        ))
        .size((font_size - 2.0).max(10.0))
        .color(appearance::MUTED),
        rule::horizontal(1).style(move |_| appearance::rule_style(theme))
    ]
    .spacing(4);
    let members = state
        .members
        .by_name()
        .filter(|member| channel.is_some() && member.voice_channel == channel);
    let count = members.clone().count();
    let rows = overlay.visible_rows(count);
    let ordered = members
        .clone()
        .filter(|member| speaking(member))
        .chain(members.filter(|member| !speaking(member)));
    let mut participants = Column::new();
    for member in ordered.take(rows) {
        let suffix = if member.voice_activity.deafened {
            copy.sound_off
        } else if member.voice_activity.muted {
            copy.microphone_muted
        } else {
            ""
        };
        let avatar = state.member_avatars.get(&member.id).or_else(|| {
            member
                .local
                .then_some(state.account_avatar.as_ref())
                .flatten()
        });
        participants = participants.push(
            row![
                container(appearance::avatar(&member.id, &member.name, avatar, 24.0))
                    .padding(2)
                    .style(move |_| container::Style {
                        border: iced::Border {
                            color: if speaking(member) {
                                appearance::ONLINE
                            } else {
                                iced::Color::TRANSPARENT
                            },
                            width: 1.5,
                            radius: 14.0.into(),
                        },
                        ..Default::default()
                    }),
                appearance::single_line(
                    if suffix.is_empty() {
                        std::borrow::Cow::Borrowed(member.name.as_str())
                    } else {
                        std::borrow::Cow::Owned(format!("{}{suffix}", member.name))
                    },
                    font_size
                )
                .color(if speaking(member) {
                    appearance::ONLINE
                } else {
                    theme.palette().text
                }),
            ]
            .height(overlay.row_height())
            .align_y(Alignment::Center)
            .spacing(8),
        );
    }
    content = content.push(participants);
    if count == 0 {
        content = content.push(text(copy.alone).size(12).color(appearance::MUTED));
    } else if count > rows {
        content = content.push(
            text((copy.more)(count - rows))
                .size(12)
                .color(appearance::MUTED),
        );
    }

    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(12)
        .clip(true)
        .style(move |_| {
            let surface = theme.extended_palette().background.weaker.color;
            container::background(iced::Color {
                a: f32::from(overlay.preferences.opacity_percent) / 100.0,
                ..surface
            })
            .border(iced::border::rounded(10))
        })
        .into()
}
