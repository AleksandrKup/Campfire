use super::{
    MainWindow, Message, PENDING_WORK_INTERVAL, chat_actions, chat_mentions, chat_web,
    game_overlay, local_shortcuts, room_files, settings, talk_input,
};
use campfire_application::{room::RoomWorkspace, session::EventSignal};
use iced::{Subscription, futures::stream, time, window};
use std::{hash::Hash, hash::Hasher, sync::Arc, time::Duration};

#[derive(Clone)]
pub(super) struct Events(pub(super) Arc<dyn EventSignal>);

impl Hash for Events {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        Arc::as_ptr(&self.0).hash(hasher);
    }
}

pub(super) fn subscriptions<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Subscription<Message> {
    let pending_work = state.settings.needs_poll(&state.tray_visibility)
        || state.participant_voice.needs_poll()
        || state.overlay.needs_poll()
        || state.history_search.is_busy()
        || state.chat_actions.needs_pin_refresh()
        || state.screen_share.needs_poll()
        || state.files.needs_poll()
        || state.close_request.is_some();
    let fullscreen = state.call_panel.grid.is_fullscreen();
    Subscription::batch([
        state
            .chat_web
            .subscription(state.window)
            .map(Message::ChatWeb),
        Subscription::run_with(state.overlay_events.clone(), |events| {
            stream::unfold(events.clone(), |events| async {
                events.0.next().await;
                Some((Message::Overlay(game_overlay::Action::ShortcutWake), events))
            })
        }),
        game_overlay::focused_events(state),
        game_overlay::window_events(&state.overlay),
        if let Some(signal) = state.live_video.repaint_signal() {
            Subscription::run_with(Events(signal), |events| {
                stream::unfold(events.clone(), |events| async {
                    events.0.next().await;
                    events.0.begin_drain();
                    Some((Message::VideoReady, events))
                })
            })
        } else {
            Subscription::none()
        },
        Subscription::run_with(state.event_signal.clone(), |events| {
            stream::unfold(events.clone(), |events| async {
                events.0.next().await;
                Some((Message::EventsReady, events))
            })
        }),
        talk_input::subscription(state.settings.talk_binding().filter(|_| {
            state.voice.channel.is_some() && !state.voice.muted && !state.voice.deafened
        })),
        settings::zoom_shortcuts(state.settings.talk_binding()).map(Message::Settings),
        state.activation.subscription().map(Message::Activation),
        state.tray.subscription().map(Message::Tray),
        iced::event::listen_with(|event, status, id| match event {
            iced::Event::Window(window::Event::Rescaled(scale)) => {
                Some(Message::ChatWeb(chat_web::Action::OwnerScale(id, scale)))
            }
            iced::Event::Window(window::Event::Focused) => Some(Message::WindowFocused(id, true)),
            iced::Event::Window(window::Event::Unfocused) => {
                Some(Message::WindowFocused(id, false))
            }
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                repeat: false,
                ..
            }) if status == iced::event::Status::Ignored => Some(Message::CallEscape(id)),
            event => local_shortcuts::listen(event, id),
        }),
        window::resize_events().map(|(id, size)| Message::WindowResized(id, size)),
        // A geometry query and its reply both repaint the window. Only arm
        // the timer after a move or resize, coalescing successive events during a drag.
        if !state.geometry_ready
            || state.tray_visibility.is_hidden()
            || state.close_request.is_some()
            || fullscreen
        {
            Subscription::none()
        } else if state.geometry_dirty {
            time::every(Duration::from_millis(350)).map(|_| Message::GeometryTick)
        } else {
            iced::event::listen_with(|event, _, id| {
                matches!(event, iced::Event::Window(window::Event::Moved(_)))
                    .then_some(Message::WindowMoved(id))
            })
        },
        window::close_requests().map(Message::CloseRequested),
        room_files::file_drop(),
        state.drafts.save_tick().map(|()| Message::Tick),
        if pending_work {
            time::every(PENDING_WORK_INTERVAL).map(|_| Message::Tick)
        } else if state.room.is_some()
            && state.transition.is_none()
            && state.chat_actions.needs_context_retry()
        {
            // A failed archive read cannot retry during backoff. Do not
            // invalidate the entire chat every 90 ms while it waits.
            time::every(chat_actions::CONTEXT_RETRY_INTERVAL).map(|_| Message::Tick)
        } else {
            Subscription::none()
        },
        if state.chat_mentions.is_open() && state.can_edit_composer() && state.menu.is_none() {
            chat_mentions::shortcuts().map(Message::ChatMentions)
        } else {
            Subscription::none()
        },
    ])
}
