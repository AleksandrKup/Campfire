mod visibility;
pub(super) use visibility::message_rows;

use super::{
    MainWindow, Message, RoomTransition, Status, appearance, call_panel, channel_index, chat,
    chat_actions, contacts, game_overlay, history_search, navigation, panel_focus, profile_card,
    room_entry, room_management, sidebar_resize, stream_window, welcome_fire,
};
use crate::live_video::OverlayPlacement as VideoOverlayPlacement;
use campfire_application::{profile::preferences::ThemeChoice, room::RoomWorkspace};
use iced::{
    Element, Length, widget::button, widget::column, widget::container, widget::row, widget::text,
    window,
};

impl<Workspace: RoomWorkspace, Exporter> MainWindow<Workspace, Exporter> {
    pub(super) fn preferred_layout(&self) -> campfire_application::room::library::Layout {
        self.layout_preview.unwrap_or(self.library.layout)
    }

    pub(super) fn channels_width(&self) -> f32 {
        let width = self.window_width / self.settings.interface_preferences().scale.factor();
        let extra_space = if self.quality_open {
            245.0
        } else if self.participants_visible {
            160.0
        } else {
            0.0
        };
        let maximum = (width - navigation::RAIL_WIDTH - extra_space - 360.0).clamp(190.0, 420.0);
        f32::from(self.preferred_layout().channels).min(maximum)
    }

    pub(super) fn members_width(&self) -> f32 {
        let width = self.window_width / self.settings.interface_preferences().scale.factor();
        let maximum =
            (width - navigation::RAIL_WIDTH - self.channels_width() - 355.0).clamp(160.0, 360.0);
        f32::from(self.preferred_layout().members).min(maximum)
    }

    pub(super) fn quality_width(&self) -> f32 {
        let width = self.window_width / self.settings.interface_preferences().scale.factor();
        (width - navigation::RAIL_WIDTH - self.channels_width() - 318.0).clamp(245.0, 420.0)
    }

    pub(super) fn call_grid_height(&self) -> f32 {
        let scale = self.settings.interface_preferences().scale.factor();
        let notice_height = if self.notice_text().is_some() {
            35.0
        } else {
            0.0
        };
        let banner_height = if self.settings.update_banner().is_some() {
            35.0
        } else {
            0.0
        };
        let available = self.window_height / scale - 58.0 - notice_height - banner_height - 26.0;
        self.call_panel
            .inline_height
            .unwrap_or_else(|| (available * 0.52).clamp(190.0, 480.0))
            .clamp(100.0, (available - 190.0).max(100.0))
    }

    pub(super) fn call_chat_visible(&self) -> bool {
        !self.call_panel.grid.is_fullscreen()
            && (self.overlay.show_call_chat || !self.call_stage_active())
    }

    pub(super) fn opening_room_page(&self) -> bool {
        self.transition == Some(RoomTransition::Opening) && !self.room_entry.is_open()
    }

    pub(super) fn animation_clock(&self) -> appearance::Clock {
        let preferences = self.settings.interface_preferences();
        let visible = !self.tray_visibility.is_hidden()
            && self.close_request.is_none()
            && !self.contacts.is_open()
            && !self.call_panel.grid.is_fullscreen();
        let start = animate_scene(
            preferences.appearance.theme,
            visible,
            preferences.reduced_motion,
            self.transition.is_none()
                && self.tray_visibility.is_focused()
                && self.room_input_available(),
        )
        .then_some(self.welcome_start);
        appearance::Clock {
            start,
            #[cfg(windows)]
            target: start.and_then(|_| self.live_video.composition()),
        }
    }
}

// Winter decorations share one monotonic clock, even across focus and dialog changes.
fn animate_scene(
    theme: ThemeChoice,
    visible: bool,
    reduced_motion: bool,
    interactive: bool,
) -> bool {
    visible && !reduced_motion && (theme == ThemeChoice::NewYear || interactive)
}

pub(super) fn window_view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    id: window::Id,
) -> Element<'_, Message> {
    // Iced rebuilds every open window on application messages, including
    // windows hidden by the tray or kept around for an overlay shortcut.
    let hidden = if state.window == Some(id) {
        state.tray_visibility.is_hidden()
    } else if state.overlay.id == Some(id) {
        !state.overlay.is_visible()
    } else {
        return visible_window(state, id);
    };
    visibility::view(hidden, || visible_window(state, id))
}

fn visible_window<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    id: window::Id,
) -> Element<'_, Message> {
    let confirm_exit = state.window == Some(id)
        && state.close_request == Some(super::window_lifecycle::ExitRequest::AwaitingHistory);
    if state.window == Some(id)
        && !confirm_exit
        && let Some(panel) = state.settings.standby()
    {
        return panel.map(Message::Settings);
    }
    let content = super::context_menu::window_input(
        window_content(state, id),
        confirm_exit,
        menu_at_window_pointer,
    );
    let panel = if confirm_exit {
        Some(unsaved_history())
    } else if state.hovering_files == Some(id) {
        let hint = if state.accepts_dropped_files(id) {
            crate::localization::tr!(drop_files_to_select_them_for_sending)
        } else {
            crate::localization::tr!(open_the_room_chat_to_drop_files)
        };
        Some(
            container(text(hint))
                .padding(16)
                .style(appearance::dialog)
                .into(),
        )
    } else {
        None
    };
    state
        .live_video
        .overlay(content, panel, VideoOverlayPlacement::CenterModal)
}

fn unsaved_history() -> Element<'static, Message> {
    use crate::localization::tr;
    container(
        column![
            text(tr!(iced_history_pending_exit_title)).size(18),
            text(tr!(iced_history_pending_exit_hint)).size(14),
            row![
                button(text(tr!(iced_history_stay)))
                    .style(appearance::quiet)
                    .on_press(Message::CancelExit),
                button(text(tr!(iced_history_discard_exit)))
                    .style(appearance::danger_button)
                    .on_press(Message::ExitWithoutSaving),
            ]
            .spacing(10),
        ]
        .spacing(14),
    )
    .max_width(436)
    .padding(20)
    .style(appearance::dialog)
    .into()
}

fn menu_at_window_pointer(mut message: Message, position: iced::Point) -> Message {
    match &mut message {
        Message::ChatActions(chat_actions::Message::OpenMenu { anchor, .. })
        | Message::Contacts(contacts::Message::FriendMenu(_, anchor))
        | Message::CallStage(call_panel::stage::Action::Menu { anchor, .. }) => {
            *anchor = position;
        }
        _ => {}
    }
    message
}

fn window_content<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    id: window::Id,
) -> Element<'_, Message> {
    if state.overlay.id == Some(id) {
        return game_overlay::view(state, id);
    }
    if let Some(player) = stream_window::view(state, id) {
        return player;
    }
    #[cfg(windows)]
    state
        .live_video
        .set_zoom(state.settings.interface_preferences().scale.factor());
    let scale = state.settings.interface_preferences().scale.factor();
    let web = state
        .chat_web
        .dialog(scale)
        .map(|dialog| dialog.map(Message::ChatWeb));
    let incoming = call_panel::incoming(state);
    let dialog = if incoming.is_some() {
        None
    } else {
        web.or_else(|| main_dialog(state))
    };
    let context = if incoming.is_none() && dialog.is_none() {
        if let Some(menu) = message_menu(state) {
            state.chat_actions.menu_anchor().map(|anchor| {
                (
                    super::context_menu::dismiss_outside(
                        menu,
                        Message::ChatActions(chat_actions::Message::DismissMenu),
                    ),
                    anchor,
                )
            })
        } else if let Some((menu, anchor)) = state.contacts.context_menu(
            state.copy.contacts,
            state.copy.place_call,
            contacts_library(state),
        ) {
            Some((
                super::context_menu::dismiss_outside(
                    menu.map(Message::Contacts),
                    Message::Contacts(contacts::Message::DismissFriendMenu),
                ),
                anchor,
            ))
        } else {
            call_panel::stage::menu(state).map(|menu| {
                (
                    super::context_menu::dismiss_outside(
                        menu,
                        Message::CallStage(call_panel::stage::Action::Dismiss),
                    ),
                    state.call_panel.tile_menu_anchor,
                )
            })
        }
    } else {
        None
    };
    let modal_visible = incoming.is_some()
        || dialog.is_some()
        || context.is_some()
        || state.hovering_files.is_some();
    let fullscreen = state.call_panel.grid.is_fullscreen();
    let placement = if !fullscreen && !state.contacts.is_open() {
        state.history_search_placement()
    } else {
        None
    };
    let drawer = match placement {
        Some(history_search::Placement::Drawer(width)) => {
            state.history_search.pane(state.copy.history_search, width)
        }
        _ => None,
    };
    let content = if fullscreen {
        let panel = call_panel::fullscreen_view(state, modal_visible);
        if let Some(notice) = state.screen_share.notice() {
            column![chat::notice(notice, state.copy.dismiss_notice), panel]
                .height(Length::Fill)
                .into()
        } else {
            panel
        }
    } else {
        view(state, modal_visible || drawer.is_some(), placement)
    };
    let layers = container(content)
        .style(appearance::workspace)
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    let layers = state
        .live_video
        .overlay(layers, drawer, VideoOverlayPlacement::Right);
    let layers = state.live_video.overlay(
        layers,
        call_panel::outgoing(state),
        VideoOverlayPlacement::TopRight,
    );
    let (context, anchor) = context.map_or((None, iced::Point::ORIGIN), |(menu, anchor)| {
        (Some(menu), anchor)
    });
    let layers =
        state
            .live_video
            .overlay(layers, context, VideoOverlayPlacement::ContextMenu(anchor));
    let (panel, placement) = if incoming.is_some() {
        (incoming, VideoOverlayPlacement::Center)
    } else {
        (dialog, VideoOverlayPlacement::CenterModal)
    };
    state.live_video.overlay(layers, panel, placement)
}

fn view<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
    modal_visible: bool,
    search_placement: Option<history_search::Placement>,
) -> Element<'_, Message> {
    let copy = state.copy;
    if state.contacts.is_open() {
        let page = state
            .contacts
            .view(
                copy.contacts,
                copy.place_call,
                copy.call.missed,
                &state.chat_web,
                contacts_library(state),
            )
            .map(Message::Contacts);
        return if let Some(banner) = state.settings.update_banner() {
            column![banner.map(Message::Settings), page]
                .height(Length::Fill)
                .into()
        } else {
            page
        };
    }
    let content = match &state.room {
        _ if state.opening_room_page() => empty_workspace(
            state,
            column![
                text(copy.opening).size(19),
                button(copy.cancel)
                    .style(appearance::quiet)
                    .on_press(Message::Leave),
            ]
            .align_x(iced::Alignment::Center)
            .spacing(12)
            .into(),
        ),
        Some(room) => chat::view(state, room, modal_visible),
        None => {
            let clock = state.animation_clock();
            let mut fire = welcome_fire::view(clock.clone());
            if state.settings.interface_preferences().appearance.theme == ThemeChoice::NewYear {
                fire = appearance::new_year::clearing(fire, clock);
            }
            empty_workspace(
                state,
                column![
                    fire,
                    text(crate::localization::tr!(welcome_join_fire)).size(27),
                    text(copy.choose_room).size(14),
                    button(copy.room_entry.add_room).on_press_maybe(
                        state
                            .room_input_available()
                            .then_some(Message::RoomEntry(room_entry::Message::Open))
                    ),
                ]
                .spacing(11)
                .align_x(iced::Alignment::Center)
                .into(),
            )
        }
    };
    let content = if state.room.is_some() && state.transition != Some(RoomTransition::Opening) {
        content
    } else {
        panel_focus::Panel::Content.wrap(content)
    };
    let mut workspace = row![
        panel_focus::Panel::Rooms.wrap(navigation::room_rail(state)),
        navigation::separator(),
        panel_focus::Panel::Channels.wrap(navigation::sidebar(state)),
        sidebar_resize::divider(sidebar_resize::Side::Channels),
        content,
    ]
    .width(Length::Fill)
    .height(Length::Fill);
    // Appending a pane leaves the timeline and its scroll state in the same widget slot.
    if let Some(history_search::Placement::Beside(width)) = search_placement
        && let Some(search) = state.history_search.pane(copy.history_search, width)
    {
        workspace = workspace.push(search);
    }
    workspace.into()
}

fn main_dialog<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let copy = state.copy;
    if let Some(panel) = call_panel::dialog(state) {
        Some(panel)
    } else if let Some(panel) = call_panel::missed_calls(state) {
        Some(panel)
    } else if let Some(panel) = state.settings.view(
        state.account_avatar.as_ref(),
        &state.overlay,
        copy.overlay,
        state.tray_visibility.available(),
        state.tray.startup_enabled(),
        state.startup_changing,
    ) {
        Some(panel.map(Message::Settings))
    } else if state.room_entry.is_open() {
        let opening = (state.transition == Some(RoomTransition::Opening))
            .then_some(state.status.as_ref().map_or(copy.opening, Status::text));
        Some(
            state
                .room_entry
                .view(copy.room_entry, opening)
                .map(Message::RoomEntry),
        )
    } else if let Some(dialog) = state.screen_share.dialog(&state.members) {
        Some(dialog.map(Message::ScreenShare))
    } else if let Some(dialog) = room_management::view(state) {
        Some(dialog)
    } else if let Some(dialog) = profile_card::view(state) {
        Some(dialog)
    } else if let Some(dialog) = state
        .chat_actions
        .view(copy.chat_actions, state.settings.talk_binding())
    {
        Some(dialog.map(Message::ChatActions))
    } else {
        state
            .room
            .as_ref()
            .and_then(|room| {
                state.files.view(
                    copy.files,
                    &room.title,
                    copy.channels[channel_index(state.drafts.channel())],
                    &state.chat_media,
                )
            })
            .map(|dialog| dialog.map(Message::Files))
    }
}

fn message_menu<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Option<Element<'_, Message>> {
    let target = state.chat_actions.menu_target()?;
    let copy = state.copy;
    let message = state
        .timeline
        .rows(&state.messages)
        .iter()
        .map(|entry| &entry.message)
        .find(|message| target.matches(message) && !message.deleted);
    let can_act = state.transition.is_none() && !state.chat_actions.is_busy();
    Some(chat_actions::context_menu(
        message,
        &state.chat_actions,
        &state.reactions,
        copy.chat_actions,
        copy.reactions,
        can_act,
    ))
}

fn contacts_library<Workspace: RoomWorkspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> contacts::LibraryView<'_> {
    contacts::LibraryView {
        copy: state.copy.library,
        preferences: &state.library,
        pending: state.library_pending,
        members: &state.members,
        playing: state.copy.settings.game_activity.playing,
        voice: &state.participant_voice,
        voice_copy: state.copy.call.participant_voice,
    }
}

fn empty_workspace<'a, Workspace: RoomWorkspace, Exporter>(
    state: &'a MainWindow<Workspace, Exporter>,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    let mut body = column![].width(Length::Fill).height(Length::Fill);
    if let Some(banner) = state.settings.update_banner() {
        body = body.push(banner.map(Message::Settings));
    }
    if let Some(status) = &state.status {
        body = body.push(chat::notice(status.text(), state.copy.dismiss_notice));
    }
    let controls = container(content).center(Length::Fill).padding(24);
    let center: Element<'a, Message> = if state.settings.interface_preferences().appearance.theme
        == ThemeChoice::NewYear
    {
        iced::widget::stack![appearance::new_year::sky(state.animation_clock()), controls].into()
    } else {
        controls.into()
    };
    container(body.push(center))
        .style(appearance::workspace)
        .into()
}

#[test]
fn winter_keeps_moving_behind_dialogs_and_when_unfocused_but_respects_reduced_motion() {
    for interactive in [true, false] {
        assert!(animate_scene(
            ThemeChoice::NewYear,
            true,
            false,
            interactive
        ));
        for theme in [ThemeChoice::Black, ThemeChoice::Classic, ThemeChoice::Slate] {
            assert_eq!(animate_scene(theme, true, false, interactive), interactive);
        }
        assert!(!animate_scene(
            ThemeChoice::NewYear,
            false,
            false,
            interactive
        ));
        assert!(!animate_scene(
            ThemeChoice::NewYear,
            true,
            true,
            interactive
        ));
    }
}
