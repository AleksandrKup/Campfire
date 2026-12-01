use super::super::stream_window;
use super::{MainWindow, Message, appearance};
use campfire_application::{
    contacts::RoomParticipant,
    room::{
        RoomWorkspace,
        layout::{self, Change, TileKey, TileRef},
    },
};
use iced::{
    Alignment, Color, Element, Length, Size,
    widget::{Column, Row, button, column, container, responsive, row, text, tooltip},
};

const BACKGROUND: Color = Color::from_rgb8(5, 5, 7);
const TILE: Color = Color::from_rgb8(37, 39, 46);
const GAP: f32 = 8.0;
const ASPECT_RATIO: f32 = 16.0 / 9.0;

enum Tile<'a> {
    Stream(&'a RoomParticipant),
    Person(&'a RoomParticipant),
}

impl<'a> Tile<'a> {
    fn key(&self) -> TileRef<'a> {
        match self {
            Self::Stream(member) => TileRef::Stream(&member.id),
            Self::Person(member) => TileRef::Person(&member.id),
        }
    }

    fn name(&self) -> &'a str {
        match self {
            Self::Stream(member) | Self::Person(member) => &member.name,
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Action {
    Menu(TileKey),
    Dismiss,
    TogglePin,
    MoveEarlier,
    MoveLater,
    Reset,
    Focus,
    ShowAll,
}

fn tiles<Workspace, Exporter>(state: &MainWindow<Workspace, Exporter>) -> Vec<Tile<'_>> {
    let mut tiles: Vec<_> = state
        .members
        .iter()
        .filter(|member| stream_window::shows_stream(state, member))
        .map(Tile::Stream)
        .collect();
    if !state.call_window.streams_only
        && let Some(channel) = state.voice.channel
    {
        tiles.extend(
            state
                .members
                .iter()
                .filter(|member| member.voice_channel == Some(channel))
                .map(Tile::Person),
        );
    }
    if let Some(room) = &state.room {
        tiles.sort_by_cached_key(|tile| room.call_layout.rank(tile.key()));
    }
    tiles
}

pub(in crate::main_window) fn reconcile<Workspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
) {
    if let Some(focused) = state.call_window.grid.focused_stream() {
        let visible = state.screen_share.is_watching(focused)
            && state
                .members
                .iter()
                .any(|member| stream_window::shows_stream(state, member) && member.id == focused);
        if !visible {
            state
                .call_window
                .grid
                .update(crate::calls::Message::ClearFocus);
        }
    }
    if let Some(key) = state.call_window.tile_menu.as_ref() {
        let visible = state.members.iter().any(|member| match key {
            TileKey::Stream(id) => stream_window::shows_stream(state, member) && member.id == *id,
            TileKey::Person(id) => {
                !state.call_window.streams_only
                    && state.voice.channel.is_some()
                    && member.voice_channel == state.voice.channel
                    && member.id == *id
            }
        });
        if !visible {
            state.call_window.tile_menu = None;
        }
    }
}

pub(in crate::main_window) fn update<Workspace: RoomWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    action: Action,
) {
    match action {
        Action::Menu(key) => state.call_window.tile_menu = Some(key),
        Action::Dismiss => state.call_window.tile_menu = None,
        Action::ShowAll => {
            state
                .call_window
                .grid
                .update(crate::calls::Message::ClearFocus);
        }
        Action::Focus => {
            if let Some(TileKey::Stream(peer)) = state.call_window.tile_menu.take()
                && state.screen_share.is_watching(&peer)
                && !state.stream_window.is_detached(&peer)
            {
                state
                    .call_window
                    .grid
                    .update(crate::calls::Message::ToggleFocus(peer));
            }
        }
        Action::TogglePin | Action::MoveEarlier | Action::MoveLater | Action::Reset => {
            if state.call_window.layout_pending {
                return;
            }
            let Some(key) = state.call_window.tile_menu.take() else {
                return;
            };
            let Some(room) = state.room.as_ref() else {
                return;
            };
            let session = room.session_id;
            let tiles = tiles(state);
            let Some(position) = tiles.iter().position(|tile| tile.key() == key.borrowed()) else {
                return;
            };
            let change = match action {
                Action::Reset => Change::Reset,
                Action::TogglePin => Change::TogglePin {
                    key,
                    visible: tiles.iter().map(|tile| tile.key().to_owned()).collect(),
                },
                Action::MoveEarlier | Action::MoveLater => {
                    let neighbour = if matches!(action, Action::MoveEarlier) {
                        position.checked_sub(1).and_then(|index| tiles.get(index))
                    } else {
                        tiles.get(position + 1)
                    };
                    let Some(neighbour) = neighbour else { return };
                    Change::Move {
                        key,
                        neighbour: neighbour.key().to_owned(),
                        visible: tiles.iter().map(|tile| tile.key().to_owned()).collect(),
                    }
                }
                _ => return,
            };
            state.request_call_layout(layout::Request::Room { session, change });
        }
    }
}

pub(super) fn menu<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let key = state.call_window.tile_menu.as_ref()?;
    let room = state.room.as_ref()?;
    let tiles = tiles(state);
    let position = tiles.iter().position(|tile| tile.key() == key.borrowed())?;
    let tile = &tiles[position];
    let copy = state.copy.call;
    let pinned = room.call_layout.is_pinned(key);
    let can_move = |candidate: &Tile<'_>| room.call_layout.is_pinned_ref(candidate.key()) == pinned;
    let earlier = position
        .checked_sub(1)
        .and_then(|index| tiles.get(index))
        .is_some_and(can_move);
    let later = tiles.get(position + 1).is_some_and(can_move);
    let mut controls = column![text(tile.name()).size(21)].spacing(10);
    if let TileKey::Stream(peer) = key {
        if let Some(statistics) = state.screen_share.playback_statistics(peer) {
            controls = controls.push(statistics.map(Message::ScreenShare));
        }
        let detached = state.stream_window.is_detached(peer);
        controls = controls.push(
            button(if detached {
                copy.show_stream_window
            } else {
                copy.open_stream_window
            })
            .style(appearance::quiet)
            .on_press(Message::OpenStreamWindow(peer.clone())),
        );
        if !detached && state.screen_share.is_watching(peer) {
            controls = controls.push(
                button(copy.enlarge_stream)
                    .style(appearance::quiet)
                    .on_press(Message::CallStage(Action::Focus)),
            );
        }
    }
    controls = controls
        .push(
            button(if pinned {
                copy.unpin_tile
            } else {
                copy.pin_tile
            })
            .style(appearance::quiet)
            .on_press(Message::CallStage(Action::TogglePin)),
        )
        .push(
            row![
                button(copy.move_earlier)
                    .style(appearance::quiet)
                    .on_press_maybe(earlier.then_some(Message::CallStage(Action::MoveEarlier))),
                button(copy.move_later)
                    .style(appearance::quiet)
                    .on_press_maybe(later.then_some(Message::CallStage(Action::MoveLater))),
            ]
            .spacing(8),
        )
        .push(
            button(copy.reset_tiles)
                .style(appearance::quiet)
                .on_press_maybe(
                    (room.call_layout != layout::CallLayout::default())
                        .then_some(Message::CallStage(Action::Reset)),
                ),
        )
        .push(
            button(state.copy.dismiss_notice)
                .style(appearance::accent)
                .on_press(Message::CallStage(Action::Dismiss)),
        );
    Some(
        container(controls)
            .width(420)
            .padding(18)
            .style(appearance::dialog)
            .into(),
    )
}

pub(super) fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    modal_visible: bool,
) -> Element<'_, Message> {
    let show_video = !cfg!(windows) || !modal_visible;
    let stage = responsive(move |available| {
        let mut tiles = tiles(state);
        if let Some(focused) = state.call_window.grid.focused_stream()
            && let Some(position) = tiles
                .iter()
                .position(|tile| tile.key() == TileRef::Stream(focused))
        {
            let focused = tiles.swap_remove(position);
            tiles.clear();
            tiles.push(focused);
        }
        if tiles.is_empty() {
            return container(text(if state.call_window.streams_only {
                state.copy.call.no_streams
            } else {
                state.copy.call.title
            }))
            .center(Length::Fill)
            .into();
        }

        let (columns, size) = fit(tiles.len(), available);
        let mut grid = Column::with_capacity(tiles.len().div_ceil(columns))
            .spacing(GAP)
            .align_x(Alignment::Center);
        for tiles in tiles.chunks(columns) {
            let mut row = Row::with_capacity(tiles.len()).spacing(GAP);
            for tile in tiles {
                row = row.push(tile_view(state, tile, size, show_video));
            }
            grid = grid.push(row);
        }
        container(grid).center(Length::Fill).into()
    });
    container(stage)
        .padding(GAP)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| appearance::panel(BACKGROUND))
        .into()
}

fn fit(tiles: usize, available: Size) -> (usize, Size) {
    let mut best = (1, Size::ZERO);
    for columns in 1..=tiles {
        let rows = tiles.div_ceil(columns);
        let width = (available.width - (columns - 1) as f32 * GAP) / columns as f32;
        let height = (available.height - (rows - 1) as f32 * GAP) / rows as f32;
        let width = width.min(height * ASPECT_RATIO);
        if width > best.1.width {
            best = (columns, Size::new(width, width / ASPECT_RATIO));
        }
    }
    best
}

fn tile_view<'a, Workspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    tile: &Tile<'a>,
    size: Size,
    show_video: bool,
) -> Element<'a, Message> {
    let (member, stream) = match *tile {
        Tile::Stream(member) => (member, true),
        Tile::Person(member) => (member, false),
    };
    let avatar_size = (size.height * 0.31).clamp(8.0, 90.0);
    let body = if stream && state.stream_window.is_detached(&member.id) {
        container(
            text(state.copy.call.in_stream_window)
                .size(13)
                .color(appearance::MUTED),
        )
        .center(Length::Fill)
        .into()
    } else if show_video && stream && state.screen_share.is_watching(&member.id) {
        state.live_video.tile(&member.id)
    } else {
        container(appearance::avatar(
            &member.id,
            &member.name,
            state.member_avatars.get(&member.id),
            avatar_size,
        ))
        .center(Length::Fill)
        .into()
    };
    let key = tile.key();
    let pinned = state
        .room
        .as_ref()
        .is_some_and(|room| room.call_layout.is_pinned_ref(key));
    let options = tooltip(
        button(appearance::icon(
            appearance::Icon::More,
            17.0,
            appearance::MUTED,
        ))
        .style(appearance::quiet)
        .padding(2)
        .on_press_with(move || Message::CallStage(Action::Menu(key.to_owned()))),
        text(state.copy.call.tile_options),
        tooltip::Position::Top,
    );
    let mut footer = row![options, text(&member.name).size(14).width(Length::Fill)]
        .align_y(Alignment::Center)
        .spacing(GAP);
    if pinned {
        footer = footer.push(
            text(state.copy.call.pinned)
                .size(11)
                .color(appearance::MUTED),
        );
    }
    if stream {
        footer = footer.push(
            state
                .screen_share
                .stream_controls(&member.id)
                .map(Message::ScreenShare),
        );
    } else {
        footer = footer.push(
            super::super::participant_voice::Panel::badges(
                member,
                state.copy.call.participant_voice,
            )
            .map(Message::ParticipantVoice),
        );
    }
    container(column![body, container(footer).padding([4.0, GAP])])
        .width(size.width)
        .height(size.height)
        .clip(true)
        .style(move |_| {
            let mut style = appearance::rounded(TILE, 7.0);
            if !stream && member.voice_activity.speaking {
                style.border = style.border.color(appearance::ONLINE).width(2.0);
            }
            style
        })
        .into()
}
