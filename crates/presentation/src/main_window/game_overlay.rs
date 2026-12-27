//! One Iced window and one owner for the overlay's view and pending settings.
use super::{MainWindow, Message};

mod settings;
mod view;
pub use campfire_application::desktop::{OverlayPlatform, ShortcutStatus};
use campfire_application::{
    profile::{
        Workspace,
        preferences::{
            CallControlsPreferences, GlobalShortcuts, OverlayPreferences, ShortcutAction,
            ShortcutBinding, ShortcutEntry, TalkShortcut,
        },
    },
    session::{EventSignal, QueueUnavailable},
};
use iced::{
    Color, Point, Size, Subscription, Task, Theme,
    keyboard::{self, Key, key::Named},
    theme::Palette,
    window,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
pub(super) use view::view;

const WIDTH: f32 = 284.0;
const SAVE_DELAY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
pub struct OverlayCopy {
    pub title: &'static str,
    pub overlay: &'static str,
    pub enabled: &'static str,
    pub opacity: &'static str,
    pub font_size: &'static str,
    pub rows: &'static str,
    pub reset_position: &'static str,
    pub reset_hint: &'static str,
    pub shortcuts: &'static str,
    pub shortcut_labels: [&'static str; ShortcutAction::ALL.len()],
    pub show_call_chat: &'static str,
    pub shortcut_issue:
        fn(&Self, &campfire_application::desktop::shortcuts::ShortcutIssue) -> String,
    pub shortcut_hint: &'static str,
    pub retry: &'static str,
    pub preview: &'static str,
    pub preview_title: &'static str,
    pub done: &'static str,
    pub save_error: &'static str,
    pub window_error: &'static str,
    pub microphone_sound: fn(bool, bool) -> String,
    pub microphone_muted: &'static str,
    pub sound_off: &'static str,
    pub more: fn(usize) -> String,
    pub alone: &'static str,
    pub channels: [&'static str; 3],
}

#[derive(Clone, Debug)]
pub(super) enum Action {
    Enabled(bool),
    Toggle,
    Opacity(u8),
    FontSize(u8),
    Rows(u8),
    Shortcut(ShortcutAction, ShortcutEntry),
    RetryShortcut,
    RetrySave,
    Preview,
    Done,
    ResetPosition,
    MainOpened,
    Anchor(Option<Point>),
    Opened(window::Id),
    Prepared(window::Id, Result<Option<f32>, String>),
    #[cfg(target_os = "linux")]
    NativePrepared(window::Id, Result<Option<f32>, String>),
    #[cfg(target_os = "linux")]
    CheckBounds(window::Id),
    #[cfg(target_os = "linux")]
    BoundsPosition(window::Id, Option<Point>),
    Moved(window::Id, Point),
    Drag(window::Id),
    Rescaled(window::Id),
    Closed(window::Id),
    ShortcutWake,
    ShortcutConfigured(u64, ShortcutStatus),
    ShortcutEvents(u64, Vec<ShortcutAction>, ShortcutStatus),
    ToggleChat,
}

#[derive(Default)]
struct Visibility {
    shown: bool,
    pending: Option<iced::task::Handle>,
}

impl Visibility {
    fn reset(&mut self) {
        if let Some(previous) = self.pending.take() {
            previous.abort();
        }
        self.shown = false;
    }

    fn sync(
        &mut self,
        shown: bool,
        resize: Task<Message>,
        apply: impl FnOnce(bool) -> Task<Message>,
    ) -> Task<Message> {
        if self.shown == shown {
            return resize;
        }
        // A resize may still be awaiting native bounds when the call changes.
        // Cancel only the stale show/hide command, preserving the layout work.
        self.reset();
        self.shown = shown;
        let (command, handle) = apply(shown).abortable();
        self.pending = Some(handle);
        resize.chain(command)
    }
}

#[test]
fn a_late_resize_cannot_hide_a_reopened_overlay_or_show_a_closed_one() {
    let apply = |shown| Task::done(Message::Overlay(Action::Enabled(shown)));
    let mut visibility = Visibility::default();
    for delayed in [false, true] {
        let _initial = visibility.sync(!delayed, Task::none(), apply);
        let (resize, preparing) = Task::perform(std::future::pending::<()>(), |_| {
            Message::Overlay(Action::Done)
        })
        .abortable();
        let _waiting = visibility.sync(delayed, resize, apply);
        let stale = visibility.pending.clone().unwrap();
        let _latest = visibility.sync(!delayed, Task::none(), apply);
        let current = visibility.pending.clone().unwrap();

        assert!(stale.is_aborted());
        assert!(!preparing.is_aborted());
        assert_eq!(visibility.shown, !delayed);
        let _unchanged = visibility.sync(!delayed, Task::none(), |_| unreachable!());
        assert!(!current.is_aborted());
        visibility.reset();
        assert!(current.is_aborted());
    }
}

pub(super) struct Panel {
    pub(super) id: Option<window::Id>,
    pub(super) theme: Theme,
    pub(super) zoom: f32,
    pub(super) preferences: OverlayPreferences,
    platform: Arc<dyn OverlayPlatform>,
    shortcuts: GlobalShortcuts,
    pub(super) show_call_chat: bool,
    shortcut_status: ShortcutStatus,
    configured: Option<(GlobalShortcuts, Option<TalkShortcut>)>,
    generation: u64,
    main_ready: bool,
    anchor: Option<Point>,
    anchor_pending: bool,
    reset_position: bool,
    preview: bool,
    ready: bool,
    visibility: Visibility,
    work_height: Option<f32>,
    layout: Option<(Size, f32)>,
    save_after: Option<Instant>,
    saving: bool,
    save_failed: bool,
    window_failed: bool,
}

impl Panel {
    pub(super) fn new(
        preferences: OverlayPreferences,
        shortcuts: GlobalShortcuts,
        show_call_chat: bool,
        platform: Arc<dyn OverlayPlatform>,
        zoom: f32,
    ) -> Self {
        Self {
            id: None,
            zoom,
            theme: Theme::custom(
                "Campfire overlay",
                Palette {
                    background: Color::TRANSPARENT,
                    ..Palette::DARK
                },
            ),
            preferences: preferences.normalized(),
            platform,
            shortcuts,
            show_call_chat,
            shortcut_status: ShortcutStatus::default(),
            configured: None,
            generation: 0,
            main_ready: false,
            anchor: None,
            anchor_pending: false,
            reset_position: false,
            preview: false,
            ready: false,
            visibility: Visibility::default(),
            work_height: None,
            layout: None,
            save_after: None,
            saving: false,
            save_failed: false,
            window_failed: false,
        }
    }

    pub(super) fn reveal_chat(&mut self) {
        if !self.show_call_chat {
            self.show_call_chat = true;
            self.changed();
        }
    }

    pub(super) fn uses_binding(
        &self,
        binding: campfire_application::profile::preferences::ShortcutBinding,
    ) -> bool {
        ShortcutAction::ALL.iter().any(|&action| {
            let entry = self.shortcuts.entry(action);
            entry.enabled && entry.binding == binding
        })
    }

    pub(super) fn event_signal(&self) -> Arc<dyn EventSignal> {
        self.platform.event_signal()
    }

    pub(super) fn previewing(&self) -> bool {
        self.preview
    }

    pub(super) fn is_visible(&self) -> bool {
        self.ready && self.visibility.shown
    }

    pub(super) fn needs_poll(&self) -> bool {
        self.saving || self.save_after.is_some()
    }

    fn changed(&mut self) {
        self.save_failed = false;
        self.save_after = Some(Instant::now() + SAVE_DELAY);
    }

    fn remember_position(&mut self, point: Point) {
        let position = Some([point.x, point.y]);
        if self.preferences.position != position
            && point.x.is_finite()
            && point.y.is_finite()
            && point.x.abs() < 1_000_000.0
            && point.y.abs() < 1_000_000.0
        {
            self.preferences.position = position;
            self.changed();
        }
    }

    pub(super) fn poll(&mut self, workspace: &mut impl Workspace, closing: bool) {
        if self.saving {
            let Some(result) = workspace.poll_call_controls_save() else {
                return;
            };
            self.saving = false;
            self.save_failed = result.is_err();
        }
        if self
            .save_after
            .is_some_and(|deadline| closing || Instant::now() >= deadline)
        {
            match workspace.save_call_controls(CallControlsPreferences {
                overlay: self.preferences.clone(),
                shortcuts: self.shortcuts.clone(),
                show_call_chat: self.show_call_chat,
            }) {
                Ok(()) => {
                    self.saving = true;
                    self.save_after = None;
                    self.save_failed = false;
                }
                Err(QueueUnavailable::Full) => {}
                Err(QueueUnavailable::Closed) => {
                    self.save_after = None;
                    self.save_failed = true;
                }
            }
        }
    }

    pub(super) fn update(&mut self, action: Action, main: window::Id) -> Task<Message> {
        match action {
            Action::Enabled(enabled) => {
                self.preferences.enabled = enabled;
                self.window_failed = false;
                self.changed();
            }
            Action::Toggle => return self.update(Action::Enabled(!self.preferences.enabled), main),
            Action::Opacity(opacity) => {
                self.preferences.opacity_percent = opacity;
                self.changed();
            }
            Action::FontSize(size) => {
                self.preferences.font_size = f32::from(size);
                self.changed();
            }
            Action::Rows(rows) => {
                self.preferences.visible_members = rows;
                self.changed();
            }
            Action::Shortcut(action, shortcut) => {
                self.shortcuts.set_entry(action, shortcut);
                self.changed();
            }
            Action::RetryShortcut => self.configured = None,
            Action::RetrySave => self.changed(),
            Action::Preview => {
                self.preview = true;
                self.window_failed = false;
            }
            Action::Done => self.preview = false,
            Action::ResetPosition => {
                self.preferences.position = None;
                self.anchor = None;
                self.reset_position = true;
                self.changed();
            }
            Action::MainOpened => self.main_ready = true,
            Action::Anchor(point) => {
                let point = point.unwrap_or(Point::ORIGIN);
                let anchor = Point::new(point.x + 20.0 * self.zoom, point.y + 60.0 * self.zoom);
                self.anchor = Some(anchor);
                self.anchor_pending = false;
                if self.reset_position {
                    self.reset_position = false;
                    if let Some(id) = self.id {
                        let platform = self.platform.clone();
                        let header = self.header_height() * self.zoom;
                        return window::move_to(id, anchor).chain(prepare(platform, id, header));
                    }
                }
            }
            Action::Opened(id) if self.id == Some(id) => {
                return prepare(self.platform.clone(), id, self.header_height() * self.zoom);
            }
            #[cfg(target_os = "linux")]
            Action::NativePrepared(id, result) if self.id == Some(id) => {
                return match result {
                    Ok(Some(physical_height)) => window::scale_factor(id).map(move |scale| {
                        Message::Overlay(Action::Prepared(
                            id,
                            Ok(Some(physical_height / scale.max(0.1))),
                        ))
                    }),
                    Ok(None) => {
                        // Wayland supplies monitor size, while its compositor owns placement.
                        // Iced reports this size after the app's zoom, unlike native work areas.
                        let zoom = self.zoom;
                        window::monitor_size(id).map(move |size| {
                            Message::Overlay(Action::Prepared(
                                id,
                                Ok(size.map(|size| size.height * zoom)),
                            ))
                        })
                    }
                    Err(error) => self.update(Action::Prepared(id, Err(error)), main),
                };
            }
            #[cfg(target_os = "linux")]
            Action::CheckBounds(id) if self.id == Some(id) && self.is_visible() => {
                return prepare(self.platform.clone(), id, self.header_height() * self.zoom);
            }
            #[cfg(target_os = "linux")]
            Action::BoundsPosition(id, Some(point)) if self.id == Some(id) => {
                self.remember_position(Point::new(point.x / self.zoom, point.y / self.zoom));
            }
            Action::Prepared(id, result) if self.id == Some(id) => match result {
                Ok(work_height) => {
                    self.work_height = work_height;
                    self.ready = true;
                    #[cfg(target_os = "linux")]
                    return window::position(id).map(move |position| {
                        Message::Overlay(Action::BoundsPosition(id, position))
                    });
                }
                Err(error) => {
                    eprintln!("game overlay: {error}");
                    self.window_failed = true;
                }
            },
            Action::Moved(id, point) if self.id == Some(id) && self.visibility.shown => {
                self.remember_position(point);
            }
            Action::Drag(id) if self.id == Some(id) => return window::drag(id),
            Action::Rescaled(id) if self.id == Some(id) => {
                return prepare(self.platform.clone(), id, self.header_height() * self.zoom);
            }
            Action::Closed(id) if self.id == Some(id) => {
                if self.preview {
                    self.preview = false;
                } else {
                    self.preferences.enabled = false;
                    self.changed();
                }
            }
            Action::ShortcutWake if self.configured.is_some() => {
                let platform = self.platform.clone();
                let generation = self.generation;
                return window::run(main, move |_| platform.shortcut_events()).map(
                    move |(actions, status)| {
                        Message::Overlay(Action::ShortcutEvents(generation, actions, status))
                    },
                );
            }
            Action::ShortcutConfigured(generation, status) if generation == self.generation => {
                self.shortcut_status = status;
            }
            Action::ToggleChat => {
                self.show_call_chat = !self.show_call_chat;
                self.changed();
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn sync(
        &mut self,
        main: window::Id,
        talk: Option<TalkShortcut>,
        in_call: bool,
        participant_count: usize,
    ) -> Task<Message> {
        if !self.main_ready {
            return Task::none();
        }
        let shortcut = (self.shortcuts.clone(), talk);
        // Portal consent stays active across language changes; descriptions are sent on registration.
        let configure = if self.configured.as_ref() != Some(&shortcut) {
            self.configured = Some(shortcut);
            self.generation = self.generation.wrapping_add(1);
            self.shortcut_status = ShortcutStatus::default();
            let platform = self.platform.clone();
            let shortcuts = self.shortcuts.clone();
            let generation = self.generation;
            let labels = crate::localization::shortcut_labels();
            window::run(main, move |window| match window.window_handle() {
                Ok(handle) => platform.configure_shortcut(handle.as_raw(), &shortcuts, talk, labels),
                Err(error) => {
                    eprintln!("Global shortcuts window: {error}");
                    ShortcutStatus {
                        errors: vec![campfire_application::desktop::shortcuts::ShortcutIssue::BackendUnavailable],
                        ..ShortcutStatus::default()
                    }
                }
            })
            .map(move |status| Message::Overlay(Action::ShortcutConfigured(generation, status)))
        } else {
            Task::none()
        };

        let required = !self.window_failed
            && (self.preview || self.preferences.enabled || self.shortcuts.overlay.enabled);
        let visible = self.preview || (self.preferences.enabled && in_call);
        let size = Size::new(WIDTH, self.height(participant_count));
        let layout = (size, self.header_height() * self.zoom);
        let window_task = match (required, self.id) {
            (false, Some(id)) => {
                self.id = None;
                self.visibility.reset();
                self.ready = false;
                self.work_height = None;
                self.layout = None;
                window::close(id)
            }
            (_, _)
                if self.reset_position
                    || (required
                        && self.id.is_none()
                        && self.preferences.position.is_none()
                        && self.anchor.is_none()) =>
            {
                if self.anchor_pending {
                    Task::none()
                } else {
                    self.anchor_pending = true;
                    window::position(main)
                        .map(|position| Message::Overlay(Action::Anchor(position)))
                }
            }
            (true, None) => {
                let origin = self
                    .preferences
                    .position
                    .map(|[x, y]| Point::new(x * self.zoom, y * self.zoom))
                    .or(self.anchor);
                let mut settings = window::Settings {
                    size,
                    visible: false,
                    transparent: true,
                    decorations: false,
                    resizable: false,
                    minimizable: false,
                    level: window::Level::AlwaysOnTop,
                    position: origin.map_or(window::Position::Default, window::Position::Specific),
                    exit_on_close_request: false,
                    ..window::Settings::default()
                };
                #[cfg(windows)]
                {
                    settings.platform_specific.skip_taskbar = true;
                }
                #[cfg(not(windows))]
                {
                    settings.platform_specific.application_id = "Campfire".into();
                }
                let (id, opened) = window::open(settings);
                self.id = Some(id);
                self.layout = Some(layout);
                opened.map(|id| Message::Overlay(Action::Opened(id)))
            }
            (true, Some(id)) if self.ready => {
                let changed = self.layout != Some(layout);
                self.layout = Some(layout);
                let resize = if changed {
                    window::resize(id, size).chain(prepare(self.platform.clone(), id, layout.1))
                } else {
                    Task::none()
                };
                self.visibility.sync(visible, resize, |shown| {
                    set_visibility(&self.platform, id, shown)
                })
            }
            _ => Task::none(),
        };
        Task::batch([configure, window_task])
    }

    pub(super) fn accept_shortcut_events(
        &mut self,
        generation: u64,
        status: ShortcutStatus,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        self.shortcut_status = status;
        true
    }

    pub(super) fn focused_shortcut(&self, event: &keyboard::Event) -> Option<ShortcutAction> {
        let keyboard::Event::KeyPressed {
            key,
            physical_key,
            modifiers,
            repeat: false,
            ..
        } = event
        else {
            return None;
        };
        if modifiers.logo() {
            return None;
        }
        let virtual_key = virtual_key(key, *physical_key)?;
        ShortcutAction::ALL.into_iter().find(|action| {
            self.shortcut_status.focused_fallback[*action as usize]
                == Some(ShortcutBinding {
                    virtual_key,
                    control: modifiers.control(),
                    alt: modifiers.alt(),
                    shift: modifiers.shift(),
                })
        })
    }

    fn header_height(&self) -> f32 {
        12.0 + self.preferences.font_size + 8.0
    }

    fn row_height(&self) -> f32 {
        (self.preferences.font_size * 1.5).max(24.0) + 6.0
    }

    fn visible_rows(&self, participants: usize) -> usize {
        let mut rows = participants.min(usize::from(self.preferences.visible_members));
        if let Some(limit) = self.work_height {
            while rows > 0 && self.height_for(participants, rows) * self.zoom > limit {
                rows -= 1;
            }
        }
        rows
    }

    fn height_for(&self, participants: usize, rows: usize) -> f32 {
        84.0 + (self.preferences.font_size - 14.0).max(0.0) * 3.0
            + rows as f32 * self.row_height()
            + if participants > rows { 22.0 } else { 0.0 }
    }

    fn height(&self, participants: usize) -> f32 {
        self.height_for(participants, self.visible_rows(participants))
    }
}

fn set_visibility(
    platform: &Arc<dyn OverlayPlatform>,
    id: window::Id,
    visible: bool,
) -> Task<Message> {
    #[cfg(windows)]
    {
        let platform = platform.clone();
        window::run(id, move |window| {
            if let Ok(handle) = window.window_handle() {
                platform.set_visibility(handle.as_raw(), visible);
            }
        })
        .discard()
    }
    #[cfg(not(windows))]
    {
        let _ = platform;
        window::set_mode(
            id,
            if visible {
                window::Mode::Windowed
            } else {
                window::Mode::Hidden
            },
        )
    }
}

fn prepare(
    platform: Arc<dyn OverlayPlatform>,
    id: window::Id,
    header_height: f32,
) -> Task<Message> {
    window::run(id, move |window| {
        let handle = window.window_handle().map_err(|error| error.to_string())?;
        platform.prepare(handle.as_raw(), header_height)
    })
    .map(move |result| {
        #[cfg(target_os = "linux")]
        let action = Action::NativePrepared(id, result);
        #[cfg(not(target_os = "linux"))]
        let action = Action::Prepared(id, result);
        Message::Overlay(action)
    })
}

fn virtual_key(key: &Key, physical_key: keyboard::key::Physical) -> Option<u16> {
    const FUNCTION_KEYS: [Named; 24] = [
        Named::F1,
        Named::F2,
        Named::F3,
        Named::F4,
        Named::F5,
        Named::F6,
        Named::F7,
        Named::F8,
        Named::F9,
        Named::F10,
        Named::F11,
        Named::F12,
        Named::F13,
        Named::F14,
        Named::F15,
        Named::F16,
        Named::F17,
        Named::F18,
        Named::F19,
        Named::F20,
        Named::F21,
        Named::F22,
        Named::F23,
        Named::F24,
    ];
    match key {
        Key::Named(key) => FUNCTION_KEYS
            .iter()
            .position(|named| named == key)
            .map(|index| 0x70 + index as u16),
        _ => key
            .to_latin(physical_key)
            .filter(char::is_ascii_alphanumeric)
            .map(|key| key.to_ascii_uppercase() as u16),
    }
}

pub(super) fn window_events(panel: &Panel) -> Subscription<Message> {
    let Some(overlay) = panel.id else {
        return Subscription::none();
    };
    let events = iced::event::listen_with(|event, _, id| match event {
        iced::Event::Window(window::Event::Moved(point)) => Some((id, Action::Moved(id, point))),
        iced::Event::Window(window::Event::Rescaled(_)) => Some((id, Action::Rescaled(id))),
        _ => None,
    })
    .with(overlay)
    .filter_map(|(overlay, (id, action))| (overlay == id).then_some(Message::Overlay(action)));
    #[cfg(target_os = "linux")]
    if panel.is_visible() {
        return Subscription::batch([
            events,
            iced::time::every(Duration::from_secs(2))
                .with(overlay)
                .map(|(id, _)| Message::Overlay(Action::CheckBounds(id))),
        ]);
    }
    events
}

pub(super) fn focused_events<Workspace, Exporter>(
    state: &MainWindow<Workspace, Exporter>,
) -> Subscription<Message> {
    if state
        .overlay
        .shortcut_status
        .focused_fallback
        .iter()
        .all(Option::is_none)
    {
        return Subscription::none();
    }
    // Deliver window input through the same reducer as native actions.
    iced::event::listen_with(|event, _, id| match event {
        iced::Event::Keyboard(event) => Some((id, event)),
        _ => None,
    })
    .map(|(id, event)| Message::ShortcutKey(id, event))
}
