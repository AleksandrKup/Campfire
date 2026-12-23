use super::{
    MainWindow, Message, PENDING_WORK_INTERVAL, chat_actions, chat_mentions, chat_web, contacts,
    game_overlay, local_shortcuts, room_entry, room_files, room_management, settings, talk_input,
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
    let pending_work = state.settings.needs_poll()
        || state.participant_voice.needs_poll()
        || state.overlay.needs_poll()
        || state.history_search.is_busy()
        || state.chat_actions.needs_pin_refresh()
        || state.screen_share.needs_poll()
        || state.files.needs_poll()
        || state.close_request.is_some();
    let fullscreen = state.call_panel.grid.is_fullscreen();
    Subscription::batch([
        if state.animate_welcome() {
            time::every(Duration::from_millis(33)).map(Message::WelcomeFrame)
        } else {
            Subscription::none()
        },
        if fullscreen {
            iced::event::listen_with(|event, _, id| match event {
                iced::Event::Mouse(
                    iced::mouse::Event::CursorMoved { .. }
                    | iced::mouse::Event::ButtonPressed(_)
                    | iced::mouse::Event::ButtonReleased(_)
                    | iced::mouse::Event::WheelScrolled { .. },
                )
                | iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { .. }) => {
                    Some(Message::CallGridActivity(id))
                }
                _ => None,
            })
        } else {
            Subscription::none()
        },
        if fullscreen && state.call_panel.toolbar_needs_tick() {
            time::every(Duration::from_millis(150)).map(Message::CallGridIdle)
        } else {
            Subscription::none()
        },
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
        game_overlay::window_events(state.overlay.id),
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
                ..
            }) if status == iced::event::Status::Ignored => Some(Message::CallEscape(id)),
            event => local_shortcuts::listen(event, id),
        }),
        window::resize_events().map(|(id, size)| Message::WindowResized(id, size)),
        time::every(Duration::from_millis(350)).map(|_| Message::GeometryTick),
        window::close_requests().map(Message::CloseRequested),
        room_files::file_drop(),
        state.drafts.save_tick().map(|()| Message::Tick),
        if pending_work {
            time::every(PENDING_WORK_INTERVAL).map(|_| Message::Tick)
        } else {
            Subscription::none()
        },
        if state.call_panel.snapshot.incoming.is_some()
            || state.call_panel.selection.is_some()
            || state.call_panel.tile_menu.is_some()
            || state.call_panel.missed_open
            || state.screen_share.dialog_open()
        {
            Subscription::none()
        } else if state.settings.is_open() {
            dismiss_shortcut().map(|_| Message::Settings(settings::Message::Close))
        } else if state.profile_card.is_some() {
            dismiss_shortcut().map(|_| Message::CloseProfileCard)
        } else if state.contacts.is_open() {
            dismiss_shortcut().map(|_| Message::Contacts(contacts::Message::Close))
        } else if state.room_entry.is_open() {
            dismiss_shortcut().map(|_| Message::RoomEntry(room_entry::Message::Cancel))
        } else if state.chat_actions.dialog_open() {
            dismiss_shortcut().map(|_| Message::ChatActions(chat_actions::Message::Cancel))
        } else if state.files.dialog_open() {
            dismiss_shortcut().map(|_| Message::Files(room_files::Message::Close))
        } else if state.menu.is_some() {
            dismiss_shortcut().map(|_| Message::DismissMenu)
        } else if state.chat_mentions.is_open() {
            chat_mentions::shortcuts().map(Message::ChatMentions)
        } else if state.room_management.open {
            dismiss_shortcut().map(|_| Message::RoomManagement(room_management::Action::Close))
        } else if state.quality_open {
            dismiss_shortcut().map(|_| Message::CloseQuality)
        } else if state.history_search.is_open() && !state.chat_media.is_open() && !fullscreen {
            dismiss_shortcut().map(Message::DismissHistory)
        } else {
            Subscription::none()
        },
    ])
}

fn dismiss_shortcut() -> Subscription<window::Id> {
    use iced::keyboard::{Event, Key, key::Named};

    iced::event::listen_with(|event, status, id| match event {
        iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Named(Named::Escape),
            repeat: false,
            ..
        }) if status == iced::event::Status::Ignored => Some(id),
        _ => None,
    })
}
