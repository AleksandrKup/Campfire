use super::super::context_menu;
use super::super::stream_window;
use super::{MainWindow, Message, appearance};
use crate::localization::tr;
use campfire_application::{
    contacts::RoomParticipant,
    room::{
        RoomWorkspace,
        layout::{self, Change, TileKey, TileRef},
    },
};
use iced::{
    Alignment, Color, Element, Font, Length, Padding, Point, Rectangle, Renderer, Size, Theme,
    font, mouse,
    widget::{
        Action as CanvasAction, Column, Row, button, canvas, column, container, mouse_area,
        responsive, row, rule, scrollable, space, stack, text, tooltip,
    },
    window,
};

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
    Menu { key: TileKey, anchor: Point },
    Dismiss,
    ToggleStatistics,
    TogglePin,
    MoveEarlier,
    MoveLater,
    Reset,
    Focus,
    FocusStream(String),
    ShowAll,
}

fn tiles<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Vec<Tile<'_>> {
    let mut tiles: Vec<_> = state
        .members
        .iter()
        .filter(|member| stream_window::shows_stream(state, member))
        .map(Tile::Stream)
        .collect();
    if !state.call_panel.streams_only {
        let channel = state.selected_voice_channel();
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

pub(in crate::main_window) fn reconcile<Workspace: RoomWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
) {
    if let Some(focused) = state.call_panel.grid.focused_stream() {
        let visible = state.screen_share.is_watching(focused)
            && state
                .members
                .iter()
                .any(|member| stream_window::shows_stream(state, member) && member.id == focused);
        if !visible {
            state
                .call_panel
                .grid
                .update(crate::calls::Message::ClearFocus);
        }
    }
    if let Some(key) = state.call_panel.tile_menu.as_ref() {
        let visible = state.members.iter().any(|member| match key {
            TileKey::Stream(id) => stream_window::shows_stream(state, member) && member.id == *id,
            TileKey::Person(id) => {
                !state.call_panel.streams_only
                    && member.voice_channel == Some(state.selected_voice_channel())
                    && member.id == *id
            }
        });
        if !visible {
            state.call_panel.tile_menu = None;
        }
    }
}

pub(in crate::main_window) fn update<Workspace: RoomWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    action: Action,
) {
    match action {
        Action::Menu { key, anchor } => {
            state.call_panel.tile_menu = Some(key);
            state.call_panel.tile_menu_anchor = anchor;
            state.call_panel.tile_menu_statistics = false;
        }
        Action::Dismiss => {
            state.call_panel.tile_menu = None;
            state.call_panel.tile_menu_statistics = false;
        }
        Action::ToggleStatistics => {
            state.call_panel.tile_menu_statistics = !state.call_panel.tile_menu_statistics;
        }
        Action::ShowAll => {
            state
                .call_panel
                .grid
                .update(crate::calls::Message::ClearFocus);
        }
        Action::Focus => {
            if let Some(TileKey::Stream(peer)) = state.call_panel.tile_menu.take()
                && state.screen_share.is_watching(&peer)
                && !state.stream_window.is_detached(&peer)
            {
                state
                    .call_panel
                    .grid
                    .update(crate::calls::Message::ToggleFocus(peer));
            }
        }
        Action::FocusStream(peer) => {
            if state.screen_share.is_watching(&peer) && !state.stream_window.is_detached(&peer) {
                state
                    .call_panel
                    .grid
                    .update(crate::calls::Message::ToggleFocus(peer));
            }
        }
        Action::TogglePin | Action::MoveEarlier | Action::MoveLater | Action::Reset => {
            if state.call_panel.layout_pending {
                return;
            }
            let Some(key) = state.call_panel.tile_menu.take() else {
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

pub(in crate::main_window) fn menu<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let key = state.call_panel.tile_menu.as_ref()?;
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
    let menu_icon =
        |kind, active, hint, action| appearance::sized_call_icon(kind, active, hint, action, 28.0);
    let header = row![
        text(tile.name())
            .size(16)
            .width(Length::Fill)
            .wrapping(text::Wrapping::WordOrGlyph),
        appearance::sized_call_icon(
            appearance::Icon::Close,
            false,
            tr!(close),
            Some(Message::CallStage(Action::Dismiss)),
            24.0,
        ),
    ]
    .align_y(Alignment::Center)
    .spacing(8);
    let mut controls = column![].spacing(6);
    if let TileKey::Stream(peer) = key {
        if let Some(audio) = state.screen_share.stream_audio_menu_controls(peer) {
            controls = controls.push(audio.map(Message::ScreenShare));
        }
        let detached = state.stream_window.is_detached(peer);
        let mut viewing = row![menu_icon(
            appearance::Icon::PopOut,
            detached,
            if detached {
                copy.show_stream_window
            } else {
                copy.open_stream_window
            },
            Some(Message::OpenStreamWindow(peer.clone())),
        )]
        .spacing(6)
        .align_y(Alignment::Center);
        if !detached && state.screen_share.is_watching(peer) {
            viewing = viewing.push(menu_icon(
                appearance::Icon::Fullscreen,
                state.call_panel.grid.focused_stream() == Some(peer.as_str()),
                copy.enlarge_stream,
                Some(Message::CallStage(Action::Focus)),
            ));
        }
        if let Tile::Stream(member) = tile {
            let watching = state.screen_share.is_watching(peer);
            if watching || !member.local {
                let label = if member.local {
                    tr!(hide_my_stream_locally)
                } else if watching {
                    tr!(stop_watching)
                } else {
                    tr!(watch_stream)
                };
                viewing = viewing.push(menu_icon(
                    appearance::Icon::Eye,
                    watching,
                    label,
                    Some(Message::ScreenShare(
                        super::super::screen_share::Message::Monitor(peer.clone(), !watching),
                    )),
                ));
            }
        }
        controls = controls.push(viewing);
    } else if let Tile::Person(member) = tile
        && !member.local
    {
        controls = controls.push(
            state
                .participant_voice
                .controls(member, copy.participant_voice, state.transition.is_none())
                .map(Message::ParticipantVoice),
        );
    }
    let layout_enabled = !state.call_panel.layout_pending;
    controls = controls
        .push(rule::horizontal(1).style(appearance::rule_style))
        .push(
            row![
                menu_icon(
                    appearance::Icon::Pin,
                    pinned,
                    if pinned {
                        copy.unpin_tile
                    } else {
                        copy.pin_tile
                    },
                    layout_enabled.then_some(Message::CallStage(Action::TogglePin)),
                ),
                space::horizontal(),
                menu_icon(
                    appearance::Icon::ArrowLeft,
                    false,
                    copy.move_earlier,
                    (layout_enabled && earlier).then_some(Message::CallStage(Action::MoveEarlier)),
                ),
                menu_icon(
                    appearance::Icon::ArrowRight,
                    false,
                    copy.move_later,
                    (layout_enabled && later).then_some(Message::CallStage(Action::MoveLater)),
                ),
                menu_icon(
                    appearance::Icon::Reset,
                    false,
                    copy.reset_tiles,
                    (layout_enabled && room.call_layout != layout::CallLayout::default())
                        .then_some(Message::CallStage(Action::Reset)),
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    if let Tile::Person(member) | Tile::Stream(member) = tile
        && let Some((label, action)) =
            super::super::room_management::organizer_action(state, member)
    {
        controls = controls
            .push(rule::horizontal(1).style(appearance::rule_style))
            .push(
                button(text(label).size(13))
                    .style(appearance::link)
                    .padding([5, 6])
                    .width(Length::Fill)
                    .on_press(action),
            );
    }
    if let TileKey::Stream(peer) = key
        && let Some(statistics) = state.screen_share.playback_statistics(peer)
    {
        controls = controls
            .push(rule::horizontal(1).style(appearance::rule_style))
            .push(
                button(
                    row![
                        text(if state.call_panel.tile_menu_statistics {
                            "▾"
                        } else {
                            "▸"
                        })
                        .size(13),
                        text(tr!(stream_statistics)).size(13),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .style(appearance::link)
                .padding([5, 6])
                .width(Length::Fill)
                .on_press(Message::CallStage(Action::ToggleStatistics)),
            );
        if state.call_panel.tile_menu_statistics {
            controls = controls.push(statistics.map(Message::ScreenShare));
        }
    }
    Some(
        container(
            column![
                header,
                rule::horizontal(1).style(appearance::rule_style),
                scrollable(controls).style(appearance::fields::scrollable),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .max_width(if matches!(tile, Tile::Person(_)) {
            320
        } else {
            400
        })
        .max_height(560)
        .padding(12)
        .style(appearance::dialog)
        .into(),
    )
}

pub(super) fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    preferred_grid_height: Option<f32>,
) -> Element<'_, Message> {
    let stage = responsive(move |available| {
        let mut tiles = tiles(state);
        if let Some(focused) = state.call_panel.grid.focused_stream()
            && let Some(position) = tiles
                .iter()
                .position(|tile| tile.key() == TileRef::Stream(focused))
        {
            let focused = tiles.swap_remove(position);
            tiles.clear();
            tiles.push(focused);
        }
        if tiles.is_empty() {
            let title = if state.call_panel.streams_only {
                state.copy.call.no_streams
            } else {
                state.copy.voice.channels[super::channel_index(state.selected_voice_channel())]
            };
            return container(
                column![
                    appearance::icon(appearance::Icon::Headphones, 24.0, appearance::MUTED),
                    text(title).size(20).font(Font {
                        weight: font::Weight::Semibold,
                        ..Font::DEFAULT
                    }),
                ]
                .align_x(Alignment::Center)
                .spacing(10),
            )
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
                row = row.push(tile_view(state, tile, size));
            }
            grid = grid.push(row);
        }
        container(grid).center(Length::Fill).into()
    });
    container(stage)
        .padding(GAP)
        .width(Length::Fill)
        .height(preferred_grid_height.map_or(Length::Fill, Length::Fixed))
        .style(appearance::stage)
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

pub(super) const DIVIDER_HEIGHT: f32 = 5.0;

pub(super) fn divider() -> Element<'static, Message> {
    canvas::Canvas::new(StageDivider)
        .width(Length::Fill)
        .height(DIVIDER_HEIGHT)
        .into()
}

struct StageDivider;

impl canvas::Program<Message> for StageDivider {
    type State = Option<f32>;

    fn update(
        &self,
        previous_y: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<CanvasAction<Message>> {
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if cursor.is_over(bounds) =>
            {
                *previous_y = cursor.position().map(|position| position.y);
                Some(CanvasAction::capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { position })
                if previous_y.is_some() =>
            {
                let old_y = previous_y.replace(position.y)?;
                Some(
                    CanvasAction::publish(Message::CallStageResize(position.y - old_y))
                        .and_capture(),
                )
            }
            canvas::Event::Mouse(
                mouse::Event::ButtonReleased(mouse::Button::Left) | mouse::Event::CursorLeft,
            )
            | canvas::Event::Window(window::Event::Unfocused) => {
                previous_y.take().map(|_| CanvasAction::capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let separator = appearance::divider(theme);
        let color = if state.is_some() || cursor.is_over(bounds) {
            theme.palette().primary
        } else {
            appearance::MUTED.scale_alpha(0.42)
        };
        frame.fill_rectangle(
            Point::new(0.0, 2.0),
            Size::new(bounds.width, 1.0),
            separator,
        );
        let handle_width = bounds.width.min(30.0);
        frame.fill(
            &canvas::Path::rounded_rectangle(
                Point::new((bounds.width - handle_width) * 0.5, 1.0),
                Size::new(handle_width, 3.0),
                1.5.into(),
            ),
            color,
        );
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.is_some() || cursor.is_over(bounds) {
            mouse::Interaction::ResizingRow
        } else {
            mouse::Interaction::default()
        }
    }
}

fn tile_view<'a, Workspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    tile: &Tile<'a>,
    size: Size,
) -> Element<'a, Message> {
    let (member, stream) = match *tile {
        Tile::Stream(member) => (member, true),
        Tile::Person(member) => (member, false),
    };
    let key = tile.key();
    let pinned = state
        .room
        .as_ref()
        .is_some_and(|room| room.call_layout.is_pinned_ref(key));
    let detached = stream && state.stream_window.is_detached(&member.id);
    let watching = stream && state.screen_share.is_watching(&member.id);
    let painting = watching && !detached;
    let large = size.width >= 160.0 && size.height >= 84.0;
    let show_watch = stream
        && !member.local
        && !watching
        && !detached
        && size.width >= 180.0
        && size.height >= 140.0;
    let show_chrome = size.height >= 42.0 && size.width >= 60.0;
    // The full-size options button and badge together need 64 logical
    // pixels. Reserve a complete line for the name even on very small tiles.
    let compact = size.height < 66.0;
    #[cfg(windows)]
    let chrome = (painting && show_chrome && state.live_video.uses_native_composition())
        .then(crate::live_video::Chrome::default);
    let cover = |content: Element<'a, Message>| {
        #[cfg(windows)]
        if let Some(chrome) = &chrome {
            return chrome.cover(content);
        }
        content
    };
    let compact_footer = if show_chrome && !large { 20.0 } else { 0.0 };
    let avatar_size = ((size.height - compact_footer) * 0.3).clamp(8.0, 90.0);
    let avatar = container(appearance::avatar(
        &member.id,
        &member.name,
        state.member_avatars.get(&member.id),
        avatar_size,
    ))
    .padding(Padding::ZERO.bottom(compact_footer))
    .center(Length::Fill);
    let body: Element<'_, Message> = if detached {
        container(
            text(state.copy.call.in_stream_window)
                .size(13)
                .color(appearance::MUTED),
        )
        .center(Length::Fill)
        .into()
    } else if painting {
        #[cfg(windows)]
        let video = if chrome.is_some() {
            state.live_video.raster_under_chrome(&member.id)
        } else {
            state.live_video.tile(&member.id)
        };
        #[cfg(not(windows))]
        let video = state.live_video.tile(&member.id);
        stack![avatar, video].into()
    } else {
        avatar.into()
    };

    let options = tooltip(
        context_menu::button_anchor(
            button(appearance::icon(
                appearance::Icon::More,
                if compact { 14.0 } else { 17.0 },
                appearance::MUTED,
            ))
            .style(appearance::link)
            .padding(if compact { 1 } else { 4 })
            .on_press(())
            .into(),
            move |anchor| {
                Message::CallStage(Action::Menu {
                    key: key.to_owned(),
                    anchor,
                })
            },
        ),
        text(state.copy.call.tile_options),
        tooltip::Position::Top,
    );
    let mut content = mouse_area(body);
    if detached {
        content = content.on_double_click(Message::OpenStreamWindow(member.id.clone()));
    } else if watching {
        content =
            content.on_double_click(Message::CallStage(Action::FocusStream(member.id.clone())));
    }
    let mut layers = stack![content];
    if show_chrome {
        let name = if member.local {
            std::borrow::Cow::Owned(tr!(you, member.name))
        } else {
            std::borrow::Cow::Borrowed(member.name.as_str())
        };
        let title = cover(if compact {
            padded_badge(appearance::single_line(name, 11.0), [2, 5])
        } else {
            badge(appearance::single_line(name, 13.0))
        });
        let audio = if stream && size.width >= 200.0 && large {
            state.screen_share.stream_audio_controls(&member.id)
        } else {
            None
        };
        let title = if stream {
            container(title).width(Length::Fill).clip(true).into()
        } else {
            title
        };
        let mut footer = row![title].spacing(4).align_y(Alignment::Center);
        if !stream
            && size.width >= 300.0
            && let Some(game) = member.presence.activity.as_deref()
        {
            footer = footer.push(badge(appearance::single_line(
                (state.copy.settings.game_activity.playing)(game),
                11.0,
            )));
        }
        if !stream {
            footer = footer.push(space().width(Length::Fill));
        }
        if stream && large {
            let pop_out = appearance::call_icon(
                appearance::Icon::PopOut,
                detached,
                if detached {
                    state.copy.call.show_stream_window
                } else {
                    state.copy.call.open_stream_window
                },
                Some(Message::OpenStreamWindow(member.id.clone())),
            );
            let controls_background = Color::from_rgba8(0, 0, 0, 0.5);
            #[cfg(windows)]
            let controls_background = if chrome.is_some() {
                Color::BLACK
            } else {
                controls_background
            };
            let controls: Element<'_, Message> = container(
                row![
                    pop_out,
                    audio.map(|controls| controls.map(Message::ScreenShare))
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding(Padding::ZERO.right(8.0))
            .style(move |_| appearance::rounded(controls_background, 9.0))
            .into();
            #[cfg(windows)]
            let controls = if let Some(chrome) = &chrome {
                chrome.cover_rounded(controls, 9.0)
            } else {
                controls
            };
            footer = footer.push(controls);
        }
        let header = row![
            cover(options.into()),
            space().width(Length::Fill),
            stream.then(|| {
                cover(padded_badge(
                    text(if large { tr!(live) } else { "●" })
                        .size(11)
                        .color(appearance::DANGER),
                    if compact { [1, 5] } else { [3, 8] },
                ))
            }),
        ]
        .align_y(Alignment::Center);
        let middle: Element<'_, Message> = if show_watch {
            container(
                button(text(tr!(watch_stream)).size(14))
                    .style(appearance::accent)
                    .on_press(Message::ScreenShare(
                        super::super::screen_share::Message::Monitor(member.id.clone(), true),
                    )),
            )
            .center(Length::Fill)
            .into()
        } else {
            space().height(Length::Fill).into()
        };
        let mut labels = column![header, middle].spacing(if compact { 0 } else { 4 });
        if pinned && size.width >= 120.0 && size.height >= 106.0 {
            labels = labels.push(cover(badge(text(state.copy.call.pinned).size(11))));
        }
        let controls = container(labels.push(footer)).padding(if compact { 2 } else { 4 });
        layers = if stream {
            layers.push(crate::live_video::controls_on_hover(controls))
        } else {
            layers.push(controls)
        };
    }
    #[cfg(windows)]
    if let Some(chrome) = chrome {
        // Draw the native plane after the Iced chrome has reported its bounds.
        layers = layers.push(state.live_video.native_above_chrome(&member.id, chrome));
    }
    let tile = container(layers)
        .width(size.width)
        .height(size.height)
        .clip(true)
        .style(move |theme| {
            let mut style = appearance::stage_tile(theme);
            if !stream && member.voice_activity.speaking {
                style.border = style.border.color(appearance::ONLINE).width(2.0);
            }
            style
        })
        .into();
    context_menu::trigger(tile, mouse::Button::Right, move |anchor| {
        Message::CallStage(Action::Menu {
            key: key.to_owned(),
            anchor,
        })
    })
}

fn badge<'a>(label: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    padded_badge(label, [3, 8])
}

fn padded_badge<'a>(
    label: impl Into<Element<'a, Message>>,
    padding: [u16; 2],
) -> Element<'a, Message> {
    container(label)
        .padding(padding)
        .clip(true)
        .style(|_| appearance::rounded(Color::from_rgba8(0, 0, 0, 170.0 / 255.0), 4.0))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_tile_keeps_sixteen_by_nine_with_no_space_reserved_for_controls() {
        let available = Size::new(828.0, 465.0);
        let (columns, tile) = fit(1, available);
        assert_eq!(columns, 1);
        assert!(tile.width <= available.width && tile.height <= available.height);
        assert_eq!(tile.height, available.height);
        assert!((tile.width / tile.height - ASPECT_RATIO).abs() < 0.001);
    }
}
