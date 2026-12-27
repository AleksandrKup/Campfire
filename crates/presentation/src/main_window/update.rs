use super::window_lifecycle::ExitRequest;
use super::{
    MAX_EVENTS_PER_TICK, MainWindow, Message, RoomTransition, Status, appearance, call_panel,
    chat_actions, chat_media, chat_mentions, contacts, game_overlay, history_search,
    local_shortcuts, panel_focus, profile_card, room_entry, room_files, room_management,
    screen_share, settings, sidebar_resize, stream_window, timeline, window_geometry,
};
use crate::WindowActivationEvent;
use campfire_application::{
    build_information::ReportExporter, calls as call_workspace, calls::Request as CallRequest,
    contacts::Workspace as ContactWorkspace, desktop::TrayEvent,
    history::retention::Workspace as RetentionWorkspace,
    network_settings::Workspace as NetworkWorkspace,
    notifications::Workspace as NotificationWorkspace, profile::Workspace as ProfileWorkspace,
    profile::avatar_settings::Workspace as AvatarWorkspace,
    profile::backup::Workspace as BackupWorkspace, profile::preferences::ShortcutAction,
    room::RoomRequest, room::RoomWorkspace, room::VoiceRequest,
    screen_share::Workspace as ScreenShareWorkspace, voice::settings::Workspace as VoiceWorkspace,
};
use iced::{Task, clipboard, widget::Id, window};
use std::{time::Duration, time::Instant};

pub(super) fn update<
    Workspace: RoomWorkspace
        + ProfileWorkspace
        + VoiceWorkspace
        + ScreenShareWorkspace
        + ContactWorkspace
        + AvatarWorkspace
        + BackupWorkspace
        + NetworkWorkspace
        + NotificationWorkspace
        + RetentionWorkspace,
    Exporter: ReportExporter,
>(
    state: &mut MainWindow<Workspace, Exporter>,
    message: Message,
) -> Task<Message> {
    // Iced will paint the new picture. No workspace poll, focus change or menu dismissal.
    if matches!(message, Message::VideoReady) {
        return Task::none();
    }
    let message = match message {
        Message::CallEscape(id) if state.window == Some(id) => main_escape(state, id),
        other => other,
    };
    refresh_contact_visibility(state);
    if matches!(
        &message,
        Message::Leave
            | Message::OpenSaved(_)
            | Message::Contacts(
                contacts::Message::OpenRoom(_)
                    | contacts::Message::Call(_)
                    | contacts::Message::PrivateCall(_)
            )
            | Message::Call(_)
            | Message::CallSelection(call_panel::selection::Action::Private)
            | Message::CloseRequested(_)
            | Message::Tray(TrayEvent::Exit)
            | Message::Library(_)
            | Message::RoomEntry(_)
            | Message::JumpToChat(_)
            | Message::HistorySearch(history_search::Message::Jump(_))
            | Message::Files(room_files::Message::Jump(..))
    ) {
        state.screen_share.flush_volumes(&mut state.workspace, true);
        // A room change must not discard a save rejected by a full queue.
        // Closing keeps its pending request and retries through close_when_idle.
        if state.screen_share.has_pending_volume_save()
            && !matches!(
                &message,
                Message::CloseRequested(_) | Message::Tray(TrayEvent::Exit)
            )
        {
            return Task::none();
        }
    }
    let task = update_inner(state, message);
    #[cfg(windows)]
    state
        .live_video
        .set_visible(!state.tray_visibility.is_hidden());
    let in_tray = state.tray_visibility.is_hidden();
    let own_window = in_tray
        && state.stream_window.window().is_some()
        && state
            .members
            .iter()
            .any(|member| member.local && state.stream_window.is_detached(&member.id));
    state.screen_share.sync_local_preview(
        state.room.as_ref().map(|room| room.session_id),
        in_tray,
        own_window,
        &mut state.workspace,
    );
    refresh_contact_visibility(state);
    // A timeline reply can arrive in the tray, on the contacts page, or
    // during a fullscreen call. Retry when the chat is actually shown.
    let chat_visible = state.window.is_some()
        && state.room.is_some()
        && !state.tray_visibility.is_hidden()
        && state.transition.is_none()
        && !state.contacts.is_open()
        && !state.settings.is_open()
        && state.call_chat_visible();
    if let Some(position) = state.timeline.position_after_layout(chat_visible) {
        return Task::batch([task, position]);
    }
    task
}

// Resolve Escape once, for the window that received it. A second listener
// could dismiss a panel behind the player or close a different window.
fn main_escape<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    id: window::Id,
) -> Message {
    if state.close_request == Some(ExitRequest::AwaitingHistory) {
        return Message::CancelExit;
    }
    if state.call_panel.snapshot.incoming.is_some()
        || state.chat_web.is_open()
        || state.call_panel.selection.is_some()
        || state.call_panel.missed_open
    {
        return Message::CallEscape(id);
    }
    let target = if state.settings.is_open() {
        Message::Settings(settings::Message::Close)
    } else if state.room_entry.is_open() {
        Message::RoomEntry(room_entry::Message::Cancel)
    } else if state.screen_share.dialog_open() {
        Message::CallEscape(id)
    } else if state.room_management.open {
        Message::RoomManagement(room_management::Action::Close)
    } else if state.profile_card.is_some() {
        Message::CloseProfileCard
    } else if state.chat_actions.menu_target().is_some() {
        Message::ChatActions(chat_actions::Message::DismissMenu)
    } else if state.chat_actions.dialog_open() {
        Message::ChatActions(chat_actions::Message::Cancel)
    } else if state.files.dialog_open() {
        Message::Files(room_files::Message::Close)
    } else if state.call_panel.tile_menu.is_some() {
        Message::CallEscape(id)
    } else if state.contacts.is_open() {
        Message::Contacts(state.contacts.escape_action())
    } else if state.menu.is_some() {
        Message::DismissMenu
    } else if state.quality_open {
        Message::CloseQuality
    } else if state.history_search.is_open()
        && !state.chat_media.is_open()
        && !state.chat_mentions.is_open()
        && state.room_input_available()
    {
        Message::HistorySearch(history_search::Message::Close)
    } else {
        Message::CallEscape(id)
    };
    visible_escape(id, state.call_panel.grid.is_fullscreen(), target)
}

fn visible_escape(id: window::Id, fullscreen: bool, target: Message) -> Message {
    // Fullscreen replaces the workspace, but its dialogs and context menus
    // still render above the call. Leave the hidden panels as they were.
    match target {
        Message::Contacts(contacts::Message::Close)
        | Message::DismissMenu
        | Message::CloseQuality
        | Message::HistorySearch(history_search::Message::Close)
            if fullscreen =>
        {
            Message::CallEscape(id)
        }
        other => other,
    }
}

#[test]
fn fullscreen_escape_skips_hidden_panels_but_dismisses_visible_menus() {
    let id = window::Id::unique();
    for panel in [
        Message::CloseQuality,
        Message::DismissMenu,
        Message::HistorySearch(history_search::Message::Close),
        Message::Contacts(contacts::Message::Close),
    ] {
        assert!(
            matches!(visible_escape(id, true, panel), Message::CallEscape(owner) if owner == id)
        );
    }
    let menu = Message::Contacts(contacts::Message::DismissFriendMenu);
    assert!(matches!(
        visible_escape(id, true, menu),
        Message::Contacts(contacts::Message::DismissFriendMenu)
    ));
    assert!(matches!(
        visible_escape(id, false, Message::CloseQuality),
        Message::CloseQuality
    ));
}

fn refresh_contact_visibility<Workspace: RoomWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
) {
    let visible = state.focused
        && !state.tray_visibility.is_hidden()
        && state.close_request.is_none()
        && state.contacts.is_open()
        && !state.settings.is_open()
        && !state.room_entry.is_open()
        && !state.room_management.open
        && state.profile_card.is_none()
        && !state.chat_web.is_open()
        && !state.call_panel.covers_contacts()
        && !state.screen_share.dialog_open()
        && !state.chat_actions.dialog_open()
        && !state.files.dialog_open()
        && state.hovering_files.is_none();
    state.contacts.set_view_visible(visible);
}

fn update_inner<
    Workspace: RoomWorkspace
        + ProfileWorkspace
        + VoiceWorkspace
        + ScreenShareWorkspace
        + ContactWorkspace
        + AvatarWorkspace
        + BackupWorkspace
        + NetworkWorkspace
        + NotificationWorkspace
        + RetentionWorkspace,
    Exporter: ReportExporter,
>(
    state: &mut MainWindow<Workspace, Exporter>,
    message: Message,
) -> Task<Message> {
    let talk_binding = state
        .settings
        .talk_binding()
        .filter(|_| state.voice.channel.is_some() && !state.voice.muted && !state.voice.deafened);
    if state.focused_talk.bind(talk_binding) {
        state.workspace.focused_talk(None);
    }
    if message.dismisses_menu() {
        state.menu = None;
    }
    match message {
        Message::ChatWeb(action)
        | Message::Contacts(contacts::Message::Web(action))
        | Message::HistorySearch(history_search::Message::Web(action)) => {
            return state
                .chat_web
                .update(action, state.window, state.settings.profile_language())
                .map(Message::ChatWeb);
        }
        Message::CallEscape(id) if state.window == Some(id) && state.chat_web.is_open() => {
            state.chat_web.close()
        }
        Message::MainOpened(id) if state.window == Some(id) => {
            let palette = appearance::desktop_palette(state.settings.theme());
            let attach = state.tray.attach(id, palette).map(Message::TrayCanHide);
            let overlay = update_overlay(state, Some(game_overlay::Action::MainOpened));
            #[cfg(windows)]
            let video = crate::live_video::window_handle(id)
                .map(move |hwnd| Message::VideoWindow(id, hwnd));
            #[cfg(not(windows))]
            let video = Task::none();
            let geometry = window_geometry::restore(
                id,
                state.geometry,
                #[cfg(windows)]
                state.native_placement.clone(),
            );
            return Task::batch([attach, overlay, video, geometry]);
        }
        Message::GeometryReady => {
            state.geometry_ready = true;
            if let Some(id) = state.window {
                return window::size(id).map(move |size| Message::WindowResized(id, size));
            }
        }
        Message::GeometryTick if state.geometry_dirty && state.close_request.is_none() => {
            if let Some(id) = state.window {
                return state.capture_geometry(id);
            }
        }
        Message::GeometryObserved(geometry) => {
            state.geometry_pending = false;
            if let Some(geometry) = geometry
                && state.geometry != Some(geometry)
                && !state.call_panel.grid.is_fullscreen()
            {
                state.geometry = Some(geometry);
                state.workspace.remember_window_geometry(geometry);
            }
        }
        Message::TrayCanHide(can_hide) => state.tray_visibility.set_can_hide(can_hide),
        Message::Tray(TrayEvent::Availability(available)) => {
            if state.tray_visibility.set_available(available)
                && ExitRequest::allows_tray(state.close_request)
            {
                return state.restore_main();
            }
        }
        Message::Tray(TrayEvent::Show) | Message::Activation(WindowActivationEvent::Requested)
            if ExitRequest::allows_tray(state.close_request) =>
        {
            return state.restore_main();
        }
        Message::Tray(TrayEvent::Exit) => {
            state.settings.cancel_microphone_check();
            if state.close_request == Some(ExitRequest::AwaitingHistory) {
                return state.restore_main();
            }
            state.close_request = state.window.map(|_| ExitRequest::Checking);
        }
        Message::CancelExit => {
            if state.close_request == Some(ExitRequest::AwaitingHistory) {
                state.close_request = None;
            }
        }
        Message::ExitWithoutSaving => {
            if state.close_request == Some(ExitRequest::AwaitingHistory) {
                state.close_request = Some(ExitRequest::Confirmed);
            }
        }
        Message::Tray(TrayEvent::ToggleStartup)
        | Message::Settings(settings::Message::ToggleStartup)
            if !state.startup_changing && state.close_request.is_none() =>
        {
            state.startup_changing = true;
            return state.tray.toggle_startup().map(Message::StartupChanged);
        }
        Message::StartupChanged(result) => {
            state.startup_changing = false;
            if result.is_err() {
                state.status = Some(Status::Text(state.copy.startup_change_failed.into()));
            }
        }
        Message::Overlay(game_overlay::Action::ShortcutEvents(generation, actions, status)) => {
            if state.overlay.accept_shortcut_events(generation, status) {
                return Task::batch(
                    actions
                        .into_iter()
                        .map(|action| apply_shortcut(state, action)),
                );
            }
        }
        Message::Overlay(action) | Message::Settings(settings::Message::Overlay(action)) => {
            return update_overlay(state, Some(action));
        }
        Message::ShortcutKey(id, event)
            if (state.window == Some(id) || state.stream_window.matches_window(id)) =>
        {
            if let Some(action) = state.overlay.focused_shortcut(&event) {
                return apply_shortcut(state, action);
            }
        }
        Message::Settings(settings::Message::Close) if state.overlay.previewing() => {
            return update_overlay(state, Some(game_overlay::Action::Done));
        }
        Message::CallEscape(id) if state.overlay.id == Some(id) => {
            return update_overlay(state, Some(game_overlay::Action::Done));
        }
        Message::CloseRequested(id) if state.overlay.id == Some(id) => {
            return update_overlay(state, Some(game_overlay::Action::Closed(id)));
        }
        Message::TalkInput(binding, input) => {
            if Some(binding) == talk_binding {
                state
                    .workspace
                    .focused_talk(state.focused_talk.update(binding, input));
            }
        }
        Message::RoomEntry(message)
            if state.panels_are_closed()
                && !state.chat_actions.dialog_open()
                && !state.files.dialog_open() =>
        {
            let available = state.can_change_room();
            let opening = state.transition == Some(RoomTransition::Opening);
            match state.room_entry.update(message, available, opening) {
                Some(room_entry::Effect::Focus) => return room_entry::focus(),
                Some(room_entry::Effect::OpenRoom(request)) => state.open(request),
                Some(room_entry::Effect::CancelOpening) => state.leave(),
                None => {}
            }
        }
        Message::Settings(settings::Message::Open(_)) if !state.room_input_available() => {}
        Message::Settings(message) => {
            if message.confirms_restore() && state.drafts.flush(&mut state.workspace, true).is_err()
            {
                state.settings.report_restore_failed();
                return Task::none();
            }
            let previous = state.settings.interface_preferences().appearance;
            let task = state
                .settings
                .update(&mut state.workspace, message, state.messages.len());
            return Task::batch([
                task.map(Message::Settings),
                state.sync_desktop_palette(previous),
                state.close_when_idle(),
            ]);
        }
        Message::Contacts(contacts::Message::Call(contact))
            if state.contacts.is_open() && state.can_change_room() =>
        {
            state.contacts.dismiss_menu();
            state.request_call(CallRequest::CallFriend(contact));
        }
        Message::Contacts(contacts::Message::PrivateCall(contact))
            if state.contacts.is_open() && state.can_change_room() =>
        {
            state.contacts.dismiss_menu();
            state.request_call(CallRequest::CallContacts([contact].into_iter().collect()));
        }
        Message::Contacts(contacts::Message::Profile(peer)) if state.contacts.is_open() => {
            if state.contacts.friend_by_peer(&peer).is_some()
                && state
                    .workspace
                    .profile_fingerprints(Some(peer.clone()))
                    .is_ok()
            {
                state.contacts.dismiss_menu();
                state.profile_card = Some(profile_card::Panel {
                    peer: Some(peer),
                    fingerprints: None,
                    show_fingerprints: false,
                });
            }
        }
        Message::Contacts(contacts::Message::Voice(message)) if state.contacts.is_open() => {
            state.participant_voice.update(
                message,
                state.room.as_ref().map(|room| room.session_id),
                &mut state.workspace,
            );
        }
        Message::Contacts(contacts::Message::MissedCalls) if state.contacts.is_open() => {
            match state.workspace.call(CallRequest::ReadMissed) {
                Ok(()) => state.call_panel.missed_open = true,
                Err(error) => state.report_call_error(call_workspace::Error::Queue(error)),
            }
        }
        Message::CloseMissedCalls => state.call_panel.missed_open = false,
        Message::Call(request) => {
            let end = matches!(request, CallRequest::End);
            if end {
                state.screen_share.prepare_call_end(&mut state.workspace);
            }
            if state.request_call(request) && end {
                state.call_panel.voice_page = false;
                state.call_panel.tile_menu = None;
                return state.call_fullscreen(crate::calls::Message::CallEnded);
            }
        }
        Message::ChooseCall if state.room_input_available() && state.transition.is_none() => {
            call_panel::selection::open(state);
        }
        Message::CallSelection(action) => call_panel::selection::update(state, action),
        Message::CallStreamsOnly(only) => state.request_call_layout(
            campfire_application::room::layout::Request::SetStreamsOnly(only),
        ),
        Message::CallStage(action) => call_panel::stage::update(state, action),
        Message::ScreenShare(message) => state.screen_share.update(
            message,
            state
                .room
                .as_ref()
                .filter(|_| state.transition.is_none())
                .map(|room| room.session_id),
            &mut state.workspace,
        ),
        Message::ParticipantVoice(message) => state.participant_voice.update(
            message,
            state
                .room
                .as_ref()
                .filter(|_| state.transition.is_none())
                .map(|room| room.session_id),
            &mut state.workspace,
        ),
        Message::CallVoice(request)
            if state.room.is_some() && state.transition.is_none() && !state.voice_pending =>
        {
            state.request_voice(request);
        }
        Message::OpenStreamWindow(peer) => {
            state.call_panel.tile_menu = None;
            return stream_window::open(state, peer);
        }
        #[cfg(windows)]
        Message::VideoWindow(id, hwnd) => {
            if state.window == Some(id) {
                state.live_video.attach(hwnd);
            } else {
                state.stream_window.attach(id, hwnd);
                if state.stream_window.matches_window(id) {
                    return state
                        .tray
                        .apply_palette(id, appearance::desktop_palette(state.settings.theme()));
                }
            }
        }
        Message::ReturnToChat => {
            return state.call_fullscreen(crate::calls::Message::ExitFullscreen);
        }
        Message::CallFullscreen => {
            return state.call_fullscreen(crate::calls::Message::ToggleFullscreen);
        }
        Message::CallToolbarVisible(visible) if state.call_panel.grid.is_fullscreen() => {
            state.call_panel.toolbar_visible = visible;
        }
        Message::CallStageResize(delta) if delta.is_finite() && state.call_chat_visible() => {
            let height = state.call_grid_height();
            state.call_panel.inline_height = Some(height + delta);
            state.call_panel.inline_height = Some(state.call_grid_height());
        }
        Message::CallEscape(id) if state.stream_window.matches_window(id) => {
            return state.stream_window.close();
        }
        Message::CallEscape(id) if state.window == Some(id) => {
            if state.call_panel.snapshot.incoming.is_some() {
                return Task::none();
            }
            if state.call_panel.selection.take().is_some()
                || state.call_panel.tile_menu.take().is_some()
                || std::mem::take(&mut state.call_panel.missed_open)
            {
                return Task::none();
            }
            if state.screen_share.dialog_open() {
                state.screen_share.update(
                    screen_share::Message::Close,
                    state.room.as_ref().map(|room| room.session_id),
                    &mut state.workspace,
                );
                return Task::none();
            }
            // main_escape has already resolved visible dialogs. The contacts
            // page can remain open underneath a call entered by global shortcut.
            if state.call_panel.grid.is_fullscreen() {
                return state.call_fullscreen(crate::calls::Message::ExitFullscreen);
            }
            if state.chat_mentions.is_open() && state.can_edit_composer() {
                let (focus, _) = state.chat_mentions.update(
                    chat_mentions::Message::Close,
                    state.drafts.text(),
                    state.drafts.selection(),
                    &state.members,
                );
                return focus.map(Message::ChatMentions);
            }
            if state.chat_media.close() {
                return Task::none();
            }
            if state.room_input_available() && !state.history_search.is_open() {
                state
                    .call_panel
                    .grid
                    .update(crate::calls::Message::ClearFocus);
            }
        }
        Message::Contacts(contacts::Message::OpenRoom(room_id))
            if state.contacts.is_open() && state.can_change_room() =>
        {
            if state.saved.iter().any(|room| room.id == room_id) {
                let _ = state
                    .contacts
                    .update(&mut state.workspace, contacts::Message::Close);
                state.open(RoomRequest::Saved(room_id));
            }
        }
        Message::Contacts(contacts::Message::Library(request)) if state.contacts.is_open() => {
            return update(state, Message::Library(request));
        }
        Message::Contacts(message) if state.contacts.is_open() || state.room_input_available() => {
            return state
                .contacts
                .update(&mut state.workspace, message)
                .map(Message::Contacts);
        }
        Message::OpenHistory { all_rooms } if state.room_input_available() => {
            return state.open_history(all_rooms);
        }
        Message::LocalShortcut(id, action, chord)
            if state.window == Some(id)
                && state.room_input_available()
                && state.menu.is_none()
                && !local_shortcuts::reserved_for_talk(chord, state.settings.talk_binding())
                && !state.overlay.uses_binding(chord) =>
        {
            use local_shortcuts::Action;
            let fullscreen = state.call_panel.grid.is_fullscreen();
            match action {
                Action::Settings if !fullscreen && !state.history_search.is_open() => {
                    return state.settings.open_profile().map(Message::Settings);
                }
                Action::Find { all_rooms } if !fullscreen => return state.open_history(all_rooms),
                Action::Panels { reverse }
                    if !fullscreen
                        && !state.history_search.is_open()
                        && !state.chat_mentions.is_open()
                        && !state.chat_media.is_open() =>
                {
                    return panel_focus::cycle(reverse);
                }
                Action::Call(ShortcutAction::Fullscreen) if state.call_stage_active() => {
                    return state.call_fullscreen(crate::calls::Message::ToggleFullscreen);
                }
                Action::Call(action @ (ShortcutAction::Mute | ShortcutAction::Deafen)) => {
                    return apply_shortcut(state, action);
                }
                _ => {}
            }
        }
        Message::HistorySearch(history_search::Message::Jump(jump))
            if state.history_search.is_open() && state.can_change_room() =>
        {
            state.history_search.close();
            state.go_to_message(jump);
        }
        Message::HistorySearch(message) if state.history_search.is_open() => {
            return state
                .history_search
                .update(message)
                .map(Message::HistorySearch);
        }
        Message::ChatActions(chat_actions::Message::Jump(target, channel))
            if state.can_change_room() =>
        {
            state.chat_actions.update(chat_actions::Message::Cancel);
            state.overlay.reveal_chat();
            state.select_channel(channel);
            timeline::jump(state, target, channel);
        }
        Message::ChatActions(message)
            if state.panels_are_closed()
                && !state.room_entry.is_open()
                && !state.files.dialog_open()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            if let Some(action) = state.chat_actions.update(message)
                && let Err(error) = state.workspace.chat_action(action)
            {
                state.chat_actions.complete(Err(error));
            }
        }
        Message::Reactions(super::reactions::Message::Set(request))
            if state.chat_actions.menu_target() == Some(&request.target)
                && !state.chat_actions.is_busy()
                && state.panels_are_closed()
                && !state.room_entry.is_open()
                && !state.files.dialog_open()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            state
                .chat_actions
                .update(chat_actions::Message::DismissMenu);
            state.reactions.update(
                super::reactions::Message::Set(request),
                &mut state.workspace,
            );
        }
        Message::Reactions(message)
            if state.room_input_available()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            state.reactions.update(message, &mut state.workspace);
        }
        Message::DropHover(id, true) => state.hovering_files = Some(id),
        Message::DropHover(id, false) if state.hovering_files == Some(id) => {
            state.hovering_files = None
        }
        Message::DropFile(id, path) => {
            state.hovering_files = None;
            if state.accepts_dropped_files(id) {
                state.files.update(room_files::Message::Dropped(path));
            }
        }
        Message::Files(room_files::Message::Image(action)) => {
            return state
                .files
                .image(action, state.attachment_images.as_ref())
                .map(Message::Files);
        }
        Message::Files(room_files::Message::Jump(target, channel))
            if state.files.dialog_open() && state.can_change_room() =>
        {
            if let Some(room) = state.room.as_ref() {
                let room = room.id.clone();
                state.files.update(room_files::Message::Close);
                state.go_to_message(timeline::Jump {
                    room,
                    channel,
                    target,
                });
            }
        }
        Message::ChatMedia(message) | Message::Files(room_files::Message::Media(message)) => {
            let editable = state.can_edit_composer();
            if editable
                && matches!(
                    message,
                    chat_media::Message::Toggle | chat_media::Message::Insert(_)
                )
            {
                state.chat_mentions.close();
            }
            let session = state.room.as_ref().map(|room| room.session_id);
            let (work, emoji) =
                state
                    .chat_media
                    .update(message, state.media_library.as_ref(), session, editable);
            if let Some(emoji) = emoji
                && state.drafts.text().len() + emoji.len()
                    <= campfire_application::chat::media::MAX_CHAT_MESSAGE_BYTES
            {
                let mut text = String::with_capacity(state.drafts.text().len() + emoji.len());
                text.push_str(state.drafts.text());
                text.push_str(emoji);
                state.drafts.edit(text);
            }
            return work.map(Message::ChatMedia);
        }
        Message::Files(message @ room_files::Message::Inspect(..)) => {
            if let Some(request) = state.files.update(message) {
                let ticket = request.ticket;
                if let Err(error) = state.workspace.files(request) {
                    state.files.reject(ticket, error);
                }
            }
        }
        Message::Files(message)
            if state.panels_are_closed()
                && !state.room_entry.is_open()
                && !state.chat_actions.dialog_open()
                && state.transition.is_none()
                && state.room.is_some() =>
        {
            if let Some(request) = state.files.update(message) {
                let ticket = request.ticket;
                if let Err(error) = state.workspace.files(request) {
                    state.files.reject(ticket, error);
                }
            }
        }
        Message::OpenSaved(room) if state.can_change_room() && state.room_input_available() => {
            if state.saved.iter().any(|entry| entry.id == room) {
                state.open(RoomRequest::Saved(room));
            }
        }
        Message::RoomSearch(query) => state.room_search = query,
        Message::Library(request) if state.can_change_room() && state.room_input_available() => {
            use campfire_application::room::library::Request;
            let leaving = matches!(&request, Request::RemoveRoom(id)
                if state.room.as_ref().is_some_and(|room| &room.id == id));
            let result = if leaving {
                state.drafts.flush(&mut state.workspace, true)
            } else {
                Ok(())
            };
            if result
                .and_then(|()| state.workspace.change_library(request))
                .is_ok()
            {
                state.library_pending = true;
                if leaving {
                    state.transition = Some(RoomTransition::Leaving);
                    state.menu = None;
                }
            } else {
                state.status = Some(state.copy.library.save_failed.into());
            }
        }
        Message::Leave
            if state.room_input_available()
                && state.transition != Some(RoomTransition::Leaving)
                && !state.sending
                && !state.voice_pending
                && !state.chat_actions.is_busy()
                && !state.reactions.is_busy()
                && !state.files.is_sending() =>
        {
            state.leave();
        }
        Message::Voice(request)
            if state.room_input_available()
                && state.room.is_some()
                && state.transition.is_none()
                && !state.voice_pending =>
        {
            state.request_voice(request);
        }
        Message::Channel(channel) if state.room_input_available() && !state.sending => {
            state.select_channel(channel);
            // An end-anchored Iced scrollable measures offsets from the bottom.
            return iced::widget::operation::snap_to(
                Id::new("chat"),
                iced::widget::operation::RelativeOffset::START,
            );
        }
        Message::TimelineLatest => {
            state.timeline.clear();
            state.refresh_message_context();
            return iced::widget::operation::snap_to(
                timeline::scroll_id(),
                iced::widget::operation::RelativeOffset::START,
            );
        }
        Message::TimelineScroll(viewport) => {
            timeline::on_scroll(state, viewport);
            state.mark_visible_chat();
        }
        Message::MarkChatRead(room, channel) if state.room_input_available() => {
            state.mark_read(room, channel);
        }
        Message::JumpToChat(jump) if state.can_change_room() => state.go_to_message(jump),
        Message::TimelinePosition(ticket, offset) => {
            return state.timeline.position_set(ticket, offset);
        }
        Message::DraftAction(action)
            if state.room_input_available() && !state.sending && state.transition.is_none() =>
        {
            if action.is_edit() {
                state.chat_mentions.close();
            }
            state.drafts.perform(action);
        }
        Message::ChatMentions(chat_mentions::Message::Navigate(id, _))
            if state.window != Some(id) => {}
        Message::ChatMentions(message) if state.can_edit_composer() => {
            if matches!(message, chat_mentions::Message::Toggle) {
                state.chat_media.close();
            }
            let (effect, edited) = state.chat_mentions.update(
                message,
                state.drafts.text(),
                state.drafts.selection(),
                &state.members,
            );
            if let Some((draft, cursor_byte)) = edited {
                state.drafts.edit(draft);
                state.drafts.move_cursor_to(cursor_byte);
            }
            return effect.map(Message::ChatMentions);
        }
        Message::Send if state.can_send() => {
            state.chat_mentions.close();
            let message = state.drafts.text().to_owned();
            match state.workspace.send(
                state.drafts.channel(),
                message,
                state.chat_media.selected(),
                state.chat_actions.reply_target(),
            ) {
                Ok(()) => state.sending = true,
                Err(error) => state.status = Some(Status::error(error, state.copy.room_status)),
            }
        }
        Message::CopyInvitation if state.room_input_available() => {
            room_management::update(
                state,
                room_management::Action::Request(
                    campfire_application::room::management::Request::CopyInvitation,
                ),
            );
        }
        Message::RoomManagement(action) => {
            if matches!(
                action,
                room_management::Action::Request(
                    campfire_application::room::management::Request::SetOrganizer { .. }
                )
            ) {
                state.call_panel.tile_menu = None;
                state.profile_card = None;
            }
            room_management::update(state, action);
        }
        Message::OpenQuality if state.room.is_some() && state.room_input_available() => {
            state.menu = None;
            state.history_search.close();
            state.quality_open = true;
        }
        Message::CloseQuality => state.quality_open = false,
        Message::OpenProfileCard(peer) if state.room_input_available() => {
            if state.workspace.profile_fingerprints(peer.clone()).is_ok() {
                state.profile_card = Some(profile_card::Panel {
                    show_fingerprints: false,
                    peer,
                    fingerprints: None,
                });
            }
        }
        Message::CloseProfileCard => state.profile_card = None,
        Message::ToggleProfileFingerprints => {
            if let Some(panel) = &mut state.profile_card {
                panel.show_fingerprints = !panel.show_fingerprints;
            }
        }
        Message::CopyFingerprint(hash) if state.profile_card.is_some() => {
            return clipboard::write(hash);
        }
        Message::ToggleMenu(menu) if state.room_input_available() => {
            state.menu = (state.menu != Some(menu)).then_some(menu);
        }
        Message::DismissMenu => state.menu = None,
        Message::ResizeSidebar(side, delta)
            if !state.library_pending && state.room_input_available() =>
        {
            let mut layout = state.preferred_layout();
            match side {
                sidebar_resize::Side::Channels => {
                    layout.channels = (f32::from(layout.channels) + delta)
                        .round()
                        .clamp(190.0, 420.0) as u16;
                }
                sidebar_resize::Side::Members => {
                    layout.members = (f32::from(layout.members) - delta)
                        .round()
                        .clamp(160.0, 360.0) as u16;
                }
            }
            state.layout_preview = Some(layout);
        }
        Message::SaveSidebar if !state.library_pending => {
            if let Some(layout) = state.layout_preview {
                if state
                    .workspace
                    .change_library(campfire_application::room::library::Request::SetLayout(
                        layout,
                    ))
                    .is_ok()
                {
                    state.library_pending = true;
                } else {
                    state.layout_preview = None;
                    state.participants_visible = state.library.layout.show_members;
                    state.status = Some(state.copy.library.save_failed.into());
                }
            }
        }
        Message::ToggleParticipants if state.room_input_available() && !state.library_pending => {
            if state.quality_open {
                state.quality_open = false;
                if state.participants_visible {
                    return Task::none();
                }
            }
            if state.history_search.is_open() {
                state.history_search.close();
                state.participants_visible = true;
            } else {
                state.participants_visible = !state.participants_visible;
            }
            let mut layout = state.preferred_layout();
            layout.show_members = state.participants_visible;
            state.layout_preview = Some(layout);
            return update(state, Message::SaveSidebar);
        }
        Message::DismissStatus if state.screen_share.notice().is_some() => {
            state.screen_share.dismiss_notice();
        }
        Message::DismissStatus if state.room_input_available() => state.status = None,
        Message::Tick | Message::EventsReady => {
            let drain_events = matches!(message, Message::EventsReady);
            if drain_events {
                state.event_signal.0.begin_drain();
            }
            if state.settings.poll_handoff(&mut state.workspace) {
                state.chat_web.close();
                return iced::exit();
            }
            state.screen_share.poll(&mut state.workspace);
            if let Some(request) = state.files.poll() {
                let ticket = request.ticket;
                if let Err(error) = state.workspace.files(request) {
                    state.files.reject(ticket, error);
                }
            }
            state.participant_voice.poll(
                state
                    .room
                    .as_ref()
                    .filter(|_| state.transition.is_none())
                    .map(|room| room.session_id),
                &mut state.workspace,
            );
            let mut delivery = None;
            if let Some(avatar) = state.settings.poll_avatar(&mut state.workspace) {
                state.account_avatar = avatar.map(appearance::DisplayAvatar::from);
            }
            if state.settings.poll_backup(&mut state.workspace)
                || state.settings.restore_is_scheduled()
            {
                state.close_request = state.window.map(|_| ExitRequest::Confirmed);
            }
            state
                .settings
                .poll_voice(&mut state.workspace, &state.tray_visibility);
            if let Some(id) = state.settings.poll_storage() {
                state.files.forget_local_copy(&id);
            }
            let _ = state.drafts.flush(&mut state.workspace, false);
            state.history_search.poll();
            let mut more_contacts = false;
            if drain_events {
                for remaining in (0..MAX_EVENTS_PER_TICK).rev() {
                    let Some(event) = state.workspace.poll_contact_event() else {
                        break;
                    };
                    more_contacts = remaining == 0;
                    #[cfg(feature = "ui-fixture")]
                    if matches!(event, campfire_application::contacts::Event::Friends(_))
                        && state
                            .room
                            .as_ref()
                            .is_some_and(|room| room.id == super::ui_fixture::CROWDED_ROOM_ID)
                    {
                        continue;
                    }
                    if let campfire_application::contacts::Event::VoiceGain(result) = &event {
                        state
                            .participant_voice
                            .apply(state.members.for_voice_update(), result.clone());
                    }
                    state.contacts.apply(event);
                }
            }
            let previous_appearance = state.settings.interface_preferences().appearance;
            let profile_focus = match state.settings.poll_profile(&mut state.workspace) {
                Some(Ok(language)) => {
                    state.copy = (state.copy_for_language)(language);
                    state.quality.refresh_labels();
                    state.tray.refresh_labels();
                    state.status = state
                        .status
                        .take()
                        .and_then(|status| status.translate(state.copy.room_status));
                    state.room_entry.set_copy(state.copy.room_status);
                    state.screen_share.set_copy(state.copy.screen_share);
                    state.settings.set_copy(state.copy.settings);
                    Task::none()
                }
                Some(Err(_)) if state.close_request.take().is_some() => {
                    state.settings.open_profile().map(Message::Settings)
                }
                _ => Task::none(),
            };
            let was_fullscreen = state.call_panel.grid.is_fullscreen();
            let mut more_room = false;
            if drain_events {
                let deadline = Instant::now() + Duration::from_millis(4);
                for remaining in (0..MAX_EVENTS_PER_TICK).rev() {
                    if Instant::now() >= deadline {
                        more_room = true;
                        break;
                    }
                    let Some(event) = state.workspace.poll() else {
                        break;
                    };
                    if let Some(next) = state.apply_room_event(event) {
                        delivery = Some(next);
                    }
                    more_room = remaining == 0;
                }
            }
            if state.close_request.is_none() {
                if state.room.is_some() && state.transition.is_none() {
                    state.chat_actions.refresh_shared_pins(&mut state.workspace);
                    state.refresh_message_context();
                }
                state.mark_visible_chat();
            }
            let overlay_task = update_overlay(state, None);
            state.settings.set_in_voice(state.voice.channel.is_some());
            let binding = state.settings.talk_binding().filter(|_| {
                state.voice.channel.is_some() && !state.voice.muted && !state.voice.deafened
            });
            if state.focused_talk.bind(binding) {
                state.workspace.focused_talk(None);
            }
            if delivery.is_none() && !state.settings.allows_notifications() {
                delivery = state.notification_policy.dismiss();
            }
            call_panel::stage::reconcile(state);
            let main_mode = if was_fullscreen
                && !state.call_panel.grid.is_fullscreen()
                && !state.tray_visibility.is_hidden()
            {
                state.apply_main_mode(false)
            } else {
                Task::none()
            };
            let stream_window = stream_window::sync(state);
            return Task::batch([
                state.deliver_notification(delivery),
                state
                    .clipboard_invitation
                    .take()
                    .map_or_else(Task::none, clipboard::write),
                state.close_when_idle(),
                main_mode,
                stream_window,
                overlay_task,
                profile_focus,
                state.sync_desktop_palette(previous_appearance),
                if more_contacts || more_room {
                    Task::done(Message::EventsReady)
                } else {
                    Task::none()
                },
            ]);
        }
        Message::WindowFocused(id, focused)
            if state.window == Some(id) || state.stream_window.matches_window(id) =>
        {
            if !focused && state.window == Some(id) {
                call_panel::stage::update(state, call_panel::stage::Action::Dismiss);
            }
            if state.window == Some(id) {
                state.focused = focused;
            }
            if !focused && state.window == Some(id) {
                state.contacts.dismiss_menu();
                state
                    .chat_actions
                    .update(chat_actions::Message::DismissMenu);
            }
            if focused {
                if state.window == Some(id) {
                    state.tray_visibility.restored();
                }
                let delivery = state.notification_policy.dismiss();
                return Task::batch([
                    state.deliver_notification(delivery),
                    state.close_when_idle(),
                ]);
            }
        }
        Message::WindowMoved(id) if state.window == Some(id) => {
            state.geometry_dirty = true;
        }
        Message::WindowResized(id, size) if state.window == Some(id) => {
            state.geometry_dirty = true;
            call_panel::stage::update(state, call_panel::stage::Action::Dismiss);
            let scale = state.settings.interface_preferences().scale.factor();
            state.window_width = size.width * scale;
            state.window_height = size.height * scale;
        }
        Message::CloseRequested(id) if state.stream_window.matches_window(id) => {
            return state.stream_window.close();
        }
        Message::CloseRequested(id) if state.window == Some(id) => {
            call_panel::stage::update(state, call_panel::stage::Action::Dismiss);
            state.chat_web.close();
            state.settings.cancel_microphone_check();
            if ExitRequest::hide_on_close(
                &mut state.close_request,
                &mut state.tray_visibility,
                state.settings.interface_preferences().close_to_tray,
            ) {
                state.focused = false;
                let _ = state.drafts.flush(&mut state.workspace, true);
                return window::set_mode(id, window::Mode::Hidden);
            }
            let geometry = state.capture_geometry(id);
            return geometry.chain(state.close_when_idle());
        }
        Message::Activation(WindowActivationEvent::Opened(id)) if state.window == Some(id) => {
            return state.activation.attach(id);
        }
        _ => {}
    }
    state.close_when_idle()
}

fn apply_shortcut<Workspace: RoomWorkspace + ProfileWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    action: ShortcutAction,
) -> Task<Message> {
    match action {
        ShortcutAction::Mute | ShortcutAction::Deafen => {
            let request = if action == ShortcutAction::Mute {
                VoiceRequest::ToggleMuted
            } else {
                VoiceRequest::ToggleDeafened
            };
            if let Err(error) = state.workspace.voice(request) {
                state.status = Some(Status::error(error, state.copy.room_status));
            }
            Task::none()
        }
        ShortcutAction::Overlay => update_overlay(state, Some(game_overlay::Action::Toggle)),
        ShortcutAction::Chat => {
            if restore_call_for_chat(&mut state.call_panel, &mut state.tray_visibility) {
                if state.call_stage_active() {
                    state.contacts.close_page();
                }
                state.overlay.reveal_chat();
                return state.apply_main_mode(false).chain(state.restore_main());
            }
            let toggle = update_overlay(state, Some(game_overlay::Action::ToggleChat));
            Task::batch([toggle, state.restore_main()])
        }
        ShortcutAction::Fullscreen => {
            let restore = state.restore_main();
            let fullscreen = state.call_fullscreen(crate::calls::Message::ToggleFullscreen);
            restore.chain(fullscreen)
        }
    }
}

// A hidden chat cannot be toggled by looking at its saved preference alone.
// Consume the tray transition here so restore_main only focuses the window
// after the single switch to windowed mode, even for a hidden fullscreen call.
fn restore_call_for_chat(call: &mut call_panel::Panel, tray: &mut super::Visibility) -> bool {
    if !tray.restored() && !call.grid.is_fullscreen() {
        return false;
    }
    call.grid.update(crate::calls::Message::ExitFullscreen);
    call.toolbar_visible = false;
    true
}

#[test]
fn chat_shortcut_reveals_from_fullscreen_or_tray_then_toggles_normally() {
    use crate::calls::Message as Call;

    for (fullscreen, hidden) in [(true, false), (false, true), (true, true), (false, false)] {
        let mut call = call_panel::Panel::default();
        call.grid.update(Call::ToggleFocus("peer".into()));
        if fullscreen {
            call.grid.update(Call::ToggleFullscreen);
            call.toolbar_visible = true;
        }
        let mut tray = super::Visibility::default();
        if hidden {
            tray.set_can_hide(true);
            tray.set_available(true);
            assert!(tray.hide_on_close(true));
        }

        assert_eq!(
            restore_call_for_chat(&mut call, &mut tray),
            fullscreen || hidden
        );
        assert!(!tray.is_hidden() && !call.grid.is_fullscreen() && !call.toolbar_visible);
        assert_eq!(call.grid.focused_stream(), Some("peer"));
        assert!(!restore_call_for_chat(&mut call, &mut tray));
    }
}

fn update_overlay<Workspace: ProfileWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    action: Option<game_overlay::Action>,
) -> Task<Message> {
    let Some(main) = state.window else {
        return Task::none();
    };
    state.overlay.zoom = state.settings.interface_preferences().scale.factor();
    let effect = action.map_or_else(Task::none, |action| state.overlay.update(action, main));
    state
        .overlay
        .poll(&mut state.workspace, state.close_request.is_some());
    let channel = state.voice.channel;
    let in_call = channel.is_some() && state.room.is_some();
    let participants =
        if in_call && (state.overlay.preferences.enabled || state.overlay.id.is_some()) {
            state
                .members
                .iter()
                .filter(|member| member.voice_channel == channel)
                .count()
        } else {
            0
        };
    let sync = state
        .overlay
        .sync(main, state.settings.talk_binding(), in_call, participants);
    Task::batch([effect, sync])
}
