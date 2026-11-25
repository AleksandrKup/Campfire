use super::Campfire;
use crate::ui::game_overlay::{self, Snapshot};
use eframe::egui;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[cfg(windows)]
mod native;
mod placement;
#[cfg(test)]
mod render_tests;
#[cfg(all(test, windows))]
mod tests;
const TITLE: &str = "Campfire — игровой оверлей";

#[derive(Clone, Default, PartialEq)]
struct WindowLayout {
    visible: bool,
    editing: bool,
    origin: egui::Pos2,
    size: egui::Vec2,
}

#[derive(Clone, Default, PartialEq)]
struct ViewState {
    snapshot: Snapshot,
    preferences: game_overlay::Preferences,
    layout: WindowLayout,
}

#[derive(Default)]
struct Commands {
    position: Option<[f32; 2]>,
    finish_editing: bool,
    disable: bool,
}

#[derive(Default)]
pub(super) struct GameOverlay {
    editing: bool,
    commands: Arc<Mutex<Commands>>,
    view: Arc<Mutex<ViewState>>,
    last_layout: Option<WindowLayout>,
    pending_origin: Option<egui::Pos2>,
    monitors: Vec<placement::Monitor>,
    monitor_refresh: Option<Instant>,
    #[cfg(test)]
    presented: Arc<Mutex<Option<Snapshot>>>,
}

fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("game_overlay")
}

fn default_origin(context: &egui::Context) -> egui::Pos2 {
    context.input(|input| {
        input
            .viewport()
            .outer_rect
            .filter(|_| input.viewport().minimized != Some(true))
            .map_or(egui::pos2(20.0, 60.0), |rect| {
                rect.min + egui::vec2(20.0, 60.0)
            })
    })
}

fn draw_cached_overlay(
    interface: &mut egui::Ui,
    view: &ViewState,
    avatars: &super::profile_avatar::AvatarCache,
) -> game_overlay::DrawResult {
    game_overlay::draw(
        interface,
        &view.snapshot,
        &view.preferences,
        view.layout.editing,
        |interface, participant| {
            avatars.show(
                interface,
                &participant.name,
                &participant.identity,
                24.0,
                participant.speaking,
            );
        },
    )
}

impl Campfire {
    pub(super) fn refresh_overlay_monitors(&mut self, frame: &eframe::Frame) {
        if (self.settings.game_overlay.enabled
            || self.game_overlay.editing
            || self.settings.global_shortcuts.overlay.enabled)
            && self
                .game_overlay
                .monitor_refresh
                .is_none_or(|last| last.elapsed() >= Duration::from_millis(500))
        {
            self.game_overlay.monitors = placement::monitors(frame);
            self.game_overlay.monitor_refresh = Some(Instant::now());
        }
    }

    pub(super) fn toggle_game_overlay(&mut self) {
        self.settings.game_overlay.enabled = !self.settings.game_overlay.enabled;
        self.game_overlay.editing = false;
        self.settings_changed_at = Some(Instant::now());
    }

    pub(super) fn draw_game_overlay_settings(&mut self, interface: &mut egui::Ui) {
        let previous = self.settings.game_overlay.clone();
        crate::ui::settings::section(interface, "Игровой оверлей", |interface| {
            interface.checkbox(
                &mut self.settings.game_overlay.enabled,
                "Показывать участников поверх игры во время звонка",
            );
            interface.label("Оверлей пропускает мышь в игру. Работает поверх оконных игр и игр без рамки; исключительный полноэкранный режим может скрывать его.");
            interface.add(
                egui::Slider::new(&mut self.settings.game_overlay.opacity_percent, 30..=100)
                    .text("Непрозрачность, %"),
            );
            interface.add(
                egui::Slider::new(&mut self.settings.game_overlay.font_size, 10.0..=24.0)
                    .text("Размер текста"),
            );
            interface.add(
                egui::Slider::new(&mut self.settings.game_overlay.visible_members, 1..=20)
                    .text("Видимых участников"),
            );
            interface.small("Говорящие показаны первыми. Остальные участники остаются в звонке.");
            if interface.button("Настроить расположение").clicked() {
                self.game_overlay.editing = true;
                interface
                    .ctx()
                    .send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Focus);
            }
            if interface
                .button("Вернуть оверлей к главному окну")
                .clicked()
            {
                self.settings.game_overlay.position = None;
                self.game_overlay.editing = true;
                self.game_overlay.pending_origin = Some(default_origin(interface.ctx()));
                self.game_overlay
                    .commands
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .position = None;
            }
            interface.small("В режиме настройки можно перетащить окно и нажать «Готово» или Esc. Сочетание для показа и скрытия настраивается ниже в глобальных сочетаниях.");
        });
        self.settings.game_overlay = self.settings.game_overlay.normalized();
        if previous != self.settings.game_overlay {
            self.settings_changed_at = Some(Instant::now());
        }
    }

    /// Logic keeps the cached overlay and native visibility current even in the tray.
    pub(super) fn update_game_overlay(&mut self, context: &egui::Context) {
        let commands = std::mem::take(
            &mut *self
                .game_overlay
                .commands
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        if commands.finish_editing {
            self.game_overlay.editing = false;
            self.game_overlay.pending_origin = None;
        }
        if commands.disable {
            self.settings.game_overlay.enabled = false;
            self.game_overlay.editing = false;
            self.settings_changed_at = Some(Instant::now());
        }
        if let Some(position) = commands.position
            && self.game_overlay.pending_origin.is_none()
            && self.settings.game_overlay.position != Some(position)
        {
            self.settings.game_overlay.position = Some(position);
            self.settings_changed_at = Some(Instant::now());
        }
        let mut preferences = self.settings.game_overlay.normalized();
        if !preferences.enabled
            && !self.game_overlay.editing
            && !self.settings.global_shortcuts.overlay.enabled
        {
            if self.game_overlay.last_layout.take().is_some() {
                context.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Visible(false));
            }
            self.game_overlay.pending_origin = None;
            return;
        }
        let visible = self.game_overlay.editing
            || (preferences.enabled && self.call.in_voice && self.room.handle.is_some());
        let mut members = if visible {
            self.room.members.clone()
        } else {
            vec![]
        };
        if let Some(own) = members
            .iter_mut()
            .find(|member| member.address.id.to_string() == self.room.own_id)
        {
            own.presence.voice = self.call.in_voice;
            own.presence.voice_channel = self.call.in_voice.then_some(self.call.voice_channel);
            own.presence.muted = self.call.muted;
            own.presence.deafened = self.call.deafened;
            own.presence.speaking = self.call.last_spoke.elapsed() < Duration::from_millis(180);
        }
        members.retain(|member| member.presence.is_in_voice_channel(self.call.voice_channel));
        let snapshot = Snapshot {
            room: if self.call.in_voice {
                format!("{} / {}", self.room.name, self.call.voice_channel.label())
            } else {
                "Предпросмотр оверлея".into()
            },
            participants: if visible && self.call.in_voice {
                game_overlay::participants(&members)
            } else {
                vec![]
            },
            muted: self.call.muted,
            deafened: self.call.deafened,
        };
        let editing = self.game_overlay.editing;
        let requested_origin = self
            .game_overlay
            .pending_origin
            .or_else(|| preferences.position.map(egui::Pos2::from))
            .or_else(|| {
                self.game_overlay
                    .last_layout
                    .as_ref()
                    .map(|layout| layout.origin)
            })
            .unwrap_or_else(|| default_origin(context));
        let zoom = context.zoom_factor();
        let pixels_per_point = context
            .input(|input| {
                input
                    .raw
                    .viewports
                    .get(&viewport_id())
                    .and_then(|viewport| viewport.native_pixels_per_point)
                    .or(input.viewport().native_pixels_per_point)
            })
            .unwrap_or(1.0)
            * zoom;
        let requested_pixels = (requested_origin.to_vec2() * pixels_per_point).to_pos2();
        let monitor = placement::nearest(&self.game_overlay.monitors, requested_pixels);
        let available = monitor.map_or_else(
            || {
                context
                    .input(|input| input.viewport().monitor_size)
                    .unwrap_or(egui::Vec2::INFINITY)
            },
            |monitor| monitor.available(zoom),
        );
        let participant_count = snapshot.participants.len();
        game_overlay::limit_rows(&mut preferences, participant_count, editing, available.y);
        let size = egui::vec2(
            284.0_f32.min(available.x),
            game_overlay::window_height(&preferences, participant_count, editing).min(available.y),
        );
        let origin = monitor.map_or(requested_origin, |monitor| {
            (monitor.clamp_origin(requested_pixels, size, zoom).to_vec2() / pixels_per_point)
                .to_pos2()
        });
        if self.game_overlay.pending_origin.is_some()
            && commands
                .position
                .is_some_and(|position| origin.distance(egui::Pos2::from(position)) < 2.0)
        {
            self.game_overlay.pending_origin = None;
            self.settings.game_overlay.position = Some(origin.into());
            self.settings_changed_at = Some(Instant::now());
        }
        let layout = WindowLayout {
            visible,
            editing,
            origin,
            size,
        };
        let view = ViewState {
            snapshot,
            preferences,
            layout: layout.clone(),
        };
        let mut current = self
            .game_overlay
            .view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let changed = *current != view;
        *current = view;
        drop(current);
        let previous = self.game_overlay.last_layout.as_ref();
        if previous.is_none_or(|previous| previous.editing != editing) {
            #[cfg(windows)]
            native::set_non_activating(!editing);
            context.send_viewport_cmd_to(
                viewport_id(),
                egui::ViewportCommand::MousePassthrough(!editing),
            );
        }
        if previous.is_none_or(|previous| previous.origin != origin) {
            context
                .send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::OuterPosition(origin));
        }
        if previous.is_none_or(|previous| previous.size != layout.size) {
            context
                .send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::InnerSize(layout.size));
        }
        if previous.is_none_or(|previous| previous.visible != layout.visible) {
            #[cfg(windows)]
            native::set_non_activating(!editing);
            context.send_viewport_cmd_to(
                viewport_id(),
                egui::ViewportCommand::Visible(layout.visible),
            );
        }
        self.game_overlay.last_layout = Some(layout);
        if changed {
            context.request_repaint_of(viewport_id());
        }
    }

    pub(super) fn draw_game_overlay(&mut self, context: &egui::Context) {
        self.update_game_overlay(context);
        if !self.settings.game_overlay.enabled
            && !self.game_overlay.editing
            && !self.settings.global_shortcuts.overlay.enabled
        {
            return;
        }
        // Prepare a hidden child while the root is visible, so a native hotkey can
        // show it later without restoring the game-obscuring main window.
        let view = self.game_overlay.view.clone();
        let layout = view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .layout
            .clone();
        let commands = self.game_overlay.commands.clone();
        let avatars = self.room.avatars.clone();
        #[cfg(test)]
        let presented = self.game_overlay.presented.clone();
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_active(false)
            .with_visible(layout.visible)
            .with_mouse_passthrough(!layout.editing)
            .with_position(layout.origin)
            .with_inner_size(layout.size);
        context.show_viewport_deferred(viewport_id(), builder, move |interface, class| {
            let view = view
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            #[cfg(windows)]
            native::set_non_activating(!view.layout.editing);
            let native = class != egui::ViewportClass::EmbeddedWindow;
            let (close, escape, position) = interface.input(|input| {
                (
                    native && input.viewport().close_requested(),
                    view.layout.editing && input.key_pressed(egui::Key::Escape),
                    input
                        .viewport()
                        .outer_rect
                        .map(|rect| [rect.min.x, rect.min.y]),
                )
            });
            let result = egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(interface, |interface| {
                    draw_cached_overlay(interface, &view, &avatars)
                })
                .inner;
            #[cfg(windows)]
            native::set_drag_region(result.drag_region, interface.ctx().pixels_per_point());
            #[cfg(target_os = "linux")]
            if view.layout.editing
                && let Some(region) = result.drag_region
            {
                let drag = interface.interact(
                    region,
                    interface.id().with("overlay_drag"),
                    egui::Sense::drag(),
                );
                if drag.drag_started() {
                    interface
                        .ctx()
                        .send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
            #[cfg(test)]
            {
                *presented.lock().unwrap() = Some(view.snapshot.clone());
            }
            if close || escape || result.finish || (view.layout.editing && position.is_some()) {
                let mut commands = commands
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                commands.disable |= close;
                commands.finish_editing |= escape || result.finish;
                if view.layout.editing {
                    commands.position = position;
                }
                interface.ctx().request_repaint_of(egui::ViewportId::ROOT);
            }
            interface
                .ctx()
                .request_repaint_after(Duration::from_millis(100));
        });
    }
}
