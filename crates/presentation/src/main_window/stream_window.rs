use super::{MainWindow, Message, appearance};
use crate::{WindowActivation, live_video::LiveVideo};
use campfire_application::{
    contacts::RoomParticipant,
    screen_share::{Request, Workspace},
    session::SessionId,
};
use iced::{
    Color, Element, Length, Task,
    widget::{container, stack, text},
    window,
};

#[derive(Default)]
pub(super) struct Panel {
    player: Option<Player>,
    waiting: Option<Target>,
}

#[derive(PartialEq, Eq)]
struct Target {
    session: SessionId,
    peer: String,
}

struct Player {
    id: window::Id,
    target: Target,
    video: LiveVideo,
}

impl Panel {
    pub(super) fn window(&self) -> Option<window::Id> {
        self.player.as_ref().map(|player| player.id)
    }

    pub(super) fn matches_window(&self, id: window::Id) -> bool {
        self.player.as_ref().is_some_and(|player| player.id == id)
    }

    pub(super) fn is_detached(&self, peer: &str) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| player.target.peer == peer)
    }

    pub(super) fn monitor_ended(&mut self, session: SessionId, peer: &str) {
        if self
            .waiting
            .as_ref()
            .is_some_and(|target| target.session == session && target.peer == peer)
        {
            self.waiting = None;
        }
    }

    pub(super) fn close(&mut self) -> Task<Message> {
        self.waiting = None;
        self.close_player()
    }

    fn close_player(&mut self) -> Task<Message> {
        self.player
            .take()
            .map_or_else(Task::none, |player| window::close(player.id))
    }

    #[cfg(windows)]
    pub(super) fn attach(&mut self, id: window::Id, hwnd: Option<isize>) {
        if let Some(player) = self.player.as_mut().filter(|player| player.id == id) {
            player.video.attach(hwnd);
        }
    }

    fn show(&mut self, target: Target, video: &LiveVideo) -> Task<Message> {
        if let Some(player) = &mut self.player {
            player.target = target;
            return WindowActivation::restore(player.id);
        }
        let (id, opened) = window::open(window::Settings {
            size: iced::Size::new(960.0, 540.0),
            min_size: Some(iced::Size::new(320.0, 180.0)),
            exit_on_close_request: false,
            ..window::Settings::default()
        });
        self.player = Some(Player {
            id,
            target,
            video: video.for_window(),
        });
        #[cfg(windows)]
        return opened.then(|id| {
            Task::batch([
                WindowActivation::restore(id),
                crate::live_video::window_handle(id)
                    .map(move |hwnd| Message::VideoWindow(id, hwnd)),
            ])
        });
        #[cfg(not(windows))]
        opened.then(WindowActivation::restore)
    }
}

pub(super) fn shows_stream<Rooms, Exporter>(
    state: &MainWindow<Rooms, Exporter>,
    member: &RoomParticipant,
) -> bool {
    if member.local {
        state.screen_share.is_watching(&member.id)
    } else {
        member.sharing
    }
}

fn available<Rooms, Exporter>(state: &MainWindow<Rooms, Exporter>, target: &Target) -> bool {
    state
        .room
        .as_ref()
        .is_some_and(|room| room.session_id == target.session)
        && state
            .members
            .iter()
            .any(|member| member.id == target.peer && shows_stream(state, member))
}

pub(super) fn open<Rooms: Workspace, Exporter>(
    state: &mut MainWindow<Rooms, Exporter>,
    peer: String,
) -> Task<Message> {
    let Some(room) = state.room.as_ref().filter(|_| state.transition.is_none()) else {
        return Task::none();
    };
    let target = Target {
        session: room.session_id,
        peer,
    };
    if !available(state, &target) {
        return Task::none();
    }
    if state.screen_share.is_watching(&target.peer) {
        state.stream_window.waiting = None;
        return show(state, target);
    }
    if state.stream_window.waiting.as_ref() == Some(&target) {
        return Task::none();
    }
    match state.workspace.screen_share(
        target.session,
        Request::Monitor {
            peer: target.peer.clone(),
            enabled: true,
        },
    ) {
        Ok(()) => state.stream_window.waiting = Some(target),
        Err(error) => state.screen_share.monitor_error(error),
    }
    Task::none()
}

pub(super) fn sync<Rooms, Exporter>(state: &mut MainWindow<Rooms, Exporter>) -> Task<Message> {
    if let Some(target) = state.stream_window.waiting.take()
        && available(state, &target)
    {
        if state.screen_share.is_watching(&target.peer) {
            return show(state, target);
        }
        state.stream_window.waiting = Some(target);
    }
    if state.stream_window.player.as_ref().is_some_and(|player| {
        !available(state, &player.target) || !state.screen_share.is_watching(&player.target.peer)
    }) {
        return state.stream_window.close_player();
    }
    Task::none()
}

fn show<Rooms, Exporter>(state: &mut MainWindow<Rooms, Exporter>, target: Target) -> Task<Message> {
    state.call_panel.remove_stream_focus(&target.peer);
    state.stream_window.show(target, &state.live_video)
}

pub(super) fn title<Rooms, Exporter>(
    state: &MainWindow<Rooms, Exporter>,
    id: window::Id,
) -> Option<String> {
    let player = state
        .stream_window
        .player
        .as_ref()
        .filter(|player| player.id == id)?;
    let name = state
        .members
        .iter()
        .find(|member| member.id == player.target.peer)
        .map_or(state.copy.call.stream, |member| member.name.as_str());
    Some(format!("{name} · Campfire"))
}

pub(super) fn view<Rooms, Exporter>(
    state: &MainWindow<Rooms, Exporter>,
    id: window::Id,
) -> Option<Element<'_, Message>> {
    let player = state
        .stream_window
        .player
        .as_ref()
        .filter(|player| player.id == id)?;
    #[cfg(windows)]
    player
        .video
        .set_zoom(state.settings.interface_preferences().scale.factor());
    let connecting =
        container(text(state.copy.call.stream_connecting).color(Color::WHITE)).center(Length::Fill);
    #[cfg(windows)]
    let chrome = player
        .video
        .uses_native_composition()
        .then(crate::live_video::Chrome::default);
    #[cfg(windows)]
    let video = if chrome.is_some() {
        player.video.raster_under_chrome(&player.target.peer)
    } else {
        player.video.tile(&player.target.peer)
    };
    #[cfg(not(windows))]
    let video = player.video.tile(&player.target.peer);
    let mut layers = stack![connecting, video];
    if let Some(audio) = state
        .screen_share
        .stream_audio_controls(&player.target.peer)
    {
        let controls: Element<'_, Message> = container(audio.map(Message::ScreenShare))
            .padding(4)
            .style(|_| appearance::rounded(Color::from_rgba8(0, 0, 0, 0.67), 8.0))
            .into();
        #[cfg(windows)]
        let controls = if let Some(chrome) = &chrome {
            chrome.cover(controls)
        } else {
            controls
        };
        layers = layers.push(crate::live_video::controls_on_hover(
            container(controls)
                .align_right(Length::Fill)
                .align_bottom(Length::Fill)
                .padding(8),
        ));
    }
    #[cfg(windows)]
    if let Some(chrome) = chrome {
        layers = layers.push(
            player
                .video
                .native_above_chrome(&player.target.peer, chrome),
        );
    }
    Some(
        container(layers)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| appearance::panel(Color::BLACK))
            .into(),
    )
}
