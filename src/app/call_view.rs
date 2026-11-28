use super::call_layout::collect_call_tiles;
use super::people::voice_volume_controls;
use super::{Action, Campfire, StreamVolume, Tile};
use crate::call_states::CallPhase;
use crate::localization::tr;
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::{self, menu};
use crate::ui::theme::{accent_color, danger_color, muted_text_color, success_color, text_color};
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

const STREAM_BUTTON_SIZE: f32 = 34.0;
const STREAM_SLIDER_WIDTH: f32 = 56.0;
const STREAM_CONTROL_GAP: f32 = 4.0;
const STREAM_AUDIO_WIDTH: f32 = STREAM_BUTTON_SIZE + STREAM_CONTROL_GAP + STREAM_SLIDER_WIDTH + 6.0;

fn stream_audio_controls(
    interface: &mut egui::Ui,
    area: egui::Rect,
    volume: &mut StreamVolume,
) -> bool {
    interface
        .painter()
        .rect_filled(area, 7.0, Color32::from_black_alpha(190));
    interface
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |interface| {
                interface.spacing_mut().item_spacing.x = STREAM_CONTROL_GAP;
                interface.spacing_mut().slider_width = STREAM_SLIDER_WIDTH;
                let (icon, tooltip) = if volume.muted {
                    (Icon::SpeakerMuted, tr!(stream_audio_unmute))
                } else {
                    (Icon::Speaker, tr!(stream_audio_mute))
                };
                let mute_clicked =
                    controls::icon_button(interface, icon, volume.muted, tooltip).clicked();
                if mute_clicked {
                    volume.muted = !volume.muted;
                }
                let mut percent = (volume.volume.clamp(0.0, 2.0) * 100.0).round() as u16;
                let slider = interface.add(
                    egui::Slider::new(&mut percent, 0..=200)
                        .show_value(false)
                        .trailing_fill(true),
                );
                slider.widget_info(|| {
                    egui::WidgetInfo::slider(
                        slider.enabled(),
                        f64::from(percent),
                        tr!(stream_audio_volume),
                    )
                });
                let changed = slider
                    .on_hover_text(tr!(stream_audio_volume_percent, percent = percent))
                    .changed();
                if changed {
                    volume.volume = f32::from(percent) / 100.0;
                }
                mute_clicked || changed
            },
        )
        .inner
}

fn placeholder_avatar_rect(
    rect: egui::Rect,
    name_height: f32,
    stream: bool,
    pinned: bool,
    status_area: Option<egui::Rect>,
) -> Option<egui::Rect> {
    let top = if stream && rect.width() >= 160.0 && rect.height() >= 84.0 {
        58.0
    } else if stream && rect.width() >= 100.0 && rect.height() >= 70.0 {
        32.0
    } else if stream {
        14.0
    } else {
        6.0
    };
    let bottom = if pinned && rect.width() >= 120.0 && rect.height() >= 90.0 {
        59.0
    } else {
        name_height + 8.0
    };
    let lower_edge = status_area.map_or(rect.bottom() - bottom, |area| area.top() - 6.0);
    let available = egui::Rect::from_min_max(
        rect.min + egui::vec2(6.0, top),
        egui::pos2(rect.right() - 6.0, lower_edge),
    );
    let size = (rect.height() * 0.3)
        .clamp(8.0, 90.0)
        .min(available.height() - 10.0)
        .min(available.width() - 10.0);
    (size >= 8.0).then(|| egui::Rect::from_center_size(available.center(), Vec2::splat(size)))
}

fn centered_call_toolbar<R>(
    interface: &mut egui::Ui,
    mut draw: impl FnMut(&mut egui::Ui) -> R,
) -> R {
    let available = interface.available_rect_before_wrap();
    let mut measurement = interface.new_child(
        egui::UiBuilder::new()
            .id_salt("call_toolbar_measurement")
            .max_rect(available)
            .invisible(),
    );
    let measured_width = measurement
        .horizontal_wrapped(&mut draw)
        .response
        .rect
        .width();
    let mut centered = available;
    centered.min.x += (available.width() - measured_width).max(0.0) / 2.0;
    interface
        .scope_builder(egui::UiBuilder::new().max_rect(centered), |interface| {
            interface.horizontal_wrapped(draw).inner
        })
        .inner
}

impl Campfire {
    pub(super) fn call_controls(&mut self, interface: &mut egui::Ui) {
        centered_call_toolbar(interface, |interface| {
            if self.fullscreen
                && controls::icon_button(interface, Icon::Back, false, tr!(back_to_chat)).clicked()
            {
                self.actions.push(Action::ToggleFull);
            }
            if controls::icon_button(
                interface,
                Icon::Microphone,
                self.call.muted,
                tr!(toggle_microphone),
            )
            .clicked()
            {
                self.actions.push(Action::ToggleMute);
            }
            if controls::icon_button(
                interface,
                Icon::Sound,
                self.call.deafened,
                tr!(toggle_all_sound),
            )
            .clicked()
            {
                self.actions.push(Action::ToggleDeafen);
            }
            let sharing_or_preparing = self.sharing.is_some() || self.pending_share.is_some();
            if controls::icon_button(
                interface,
                Icon::Share,
                sharing_or_preparing,
                if sharing_or_preparing {
                    tr!(stop_sharing)
                } else {
                    tr!(share_screen)
                },
            )
            .clicked()
            {
                self.actions.push(if sharing_or_preparing {
                    Action::StopShare
                } else {
                    Action::ShowShare
                });
            }
            if self.pending_share.is_some() {
                interface
                    .spinner()
                    .on_hover_text(tr!(preparing_the_stream_source));
            } else if self.sharing.is_some() && interface.button(tr!(change_source)).clicked() {
                self.actions.push(Action::ShowShare);
            }
            if self.sharing.is_some()
                && controls::icon_button(
                    interface,
                    Icon::Eye,
                    !self.settings.hide_own_stream,
                    if self.settings.hide_own_stream {
                        tr!(show_my_stream_locally)
                    } else {
                        tr!(hide_my_stream_locally)
                    },
                )
                .clicked()
            {
                self.actions.push(Action::ToggleOwnStream);
            }
            if self.call.in_voice || sharing_or_preparing {
                if controls::icon_button(interface, Icon::Hangup, true, tr!(disconnect_from_call))
                    .clicked()
                {
                    self.actions.push(Action::EndCall);
                }
            } else if self.room.handle.is_some() && interface.button(tr!(join_voice_chat)).clicked()
            {
                self.actions.push(Action::JoinVoice);
            }
            interface.separator();
            if interface
                .selectable_label(self.settings.game_overlay.enabled, tr!(overlay))
                .clicked()
            {
                self.actions.push(Action::ToggleGameOverlay);
            }
            interface.checkbox(&mut self.settings.only_streams, tr!(streams_only));
            if controls::icon_button(
                interface,
                Icon::Fullscreen,
                false,
                if self.fullscreen {
                    tr!(exit_full_screen)
                } else {
                    tr!(full_screen)
                },
            )
            .clicked()
            {
                self.actions.push(Action::ToggleFull);
            }
            if self.focus.is_some() && interface.button(tr!(show_all)).clicked() {
                self.focus = None;
            }
        });
    }

    pub(super) fn draw_call_stage(&mut self, interface: &mut egui::Ui, size: Vec2) {
        let mut tiles = collect_call_tiles(
            &self.room.members,
            &self.room.own_id,
            self.sharing.is_some() && !self.settings.hide_own_stream,
            self.settings.only_streams,
            self.call.voice_channel,
        );
        if let Some(focus) = &self.focus {
            tiles.retain(
                |tile| matches!(tile,Tile::Stream(member)if member.address.id.to_string()==*focus),
            );
        }
        if let Some(layout) = self
            .room
            .id
            .as_ref()
            .and_then(|room_id| self.settings.call_layouts.get(room_id))
        {
            layout.arrange(&mut tiles, Tile::key);
        }
        let visible_tiles: Vec<_> = tiles.iter().map(Tile::key).collect();
        let count = tiles.len();
        let size = egui::vec2(size.x.max(1.0), size.y.max(1.0));
        let (rect, _) = interface.allocate_exact_size(size, egui::Sense::hover());
        interface
            .painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(5, 5, 7));
        if tiles.is_empty() {
            interface.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink(20.0))
                    .layout(egui::Layout::top_down(egui::Align::Center)),
                |interface| {
                    interface.add_space((size.y * 0.27).max(8.0));
                    interface.label(
                        RichText::new(if self.settings.only_streams {
                            tr!(no_active_streams)
                        } else {
                            self.call.voice_channel.label()
                        })
                        .size(21.0),
                    );
                    interface.label(
                        RichText::new(tr!(chat_play_and_share_your_screen_with_friends))
                            .color(muted_text_color()),
                    );
                },
            );
            interface.advance_cursor_after_rect(rect);
            return;
        }
        let gap = 8.0;
        let mut best = (1usize, 0.0f32, 0.0f32);
        for column_count in 1..=count {
            let rows = count.div_ceil(column_count);
            let tile_width = ((size.x - gap * (column_count - 1) as f32) / column_count as f32)
                .min((size.y - gap * (rows - 1) as f32) / rows as f32 * 16.0 / 9.0);
            if tile_width > best.1 {
                best = (column_count, tile_width, tile_width * 9.0 / 16.0);
            }
        }
        let (column_count, tile_width, tile_height) = best;
        let rows = count.div_ceil(column_count);
        let top =
            rect.top() + (size.y - (tile_height * rows as f32 + gap * (rows - 1) as f32)) * 0.5;
        for (index, tile) in tiles.into_iter().enumerate() {
            let row = index / column_count;
            let column_index = index % column_count;
            let total = (count - row * column_count).min(column_count);
            let x = rect.left()
                + (size.x - (tile_width * total as f32 + gap * total.saturating_sub(1) as f32))
                    * 0.5
                + column_index as f32 * (tile_width + gap);
            let tile_rectangle = egui::Rect::from_min_size(
                egui::pos2(x, top + row as f32 * (tile_height + gap)),
                egui::vec2(tile_width, tile_height),
            );
            interface.scope_builder(
                egui::UiBuilder::new().max_rect(tile_rectangle),
                |interface| {
                    interface.set_clip_rect(interface.clip_rect().intersect(tile_rectangle));
                    self.draw_call_tile(interface, tile, &visible_tiles, tile_rectangle);
                },
            );
        }
        interface.advance_cursor_after_rect(rect);
    }

    fn draw_call_tile(
        &mut self,
        interface: &mut egui::Ui,
        tile: Tile,
        visible_tiles: &[super::call_layout::TileKey],
        rect: egui::Rect,
    ) {
        let tile_key = tile.key();
        let (is_stream, member) = match tile {
            Tile::Stream(member) => (true, member),
            Tile::Person(member) => (false, member),
        };
        let id = member.address.id.to_string();
        let name_height = if rect.height() < 70.0 { 16.0 } else { 23.0 };
        let pinned = self
            .room
            .id
            .as_ref()
            .and_then(|room_id| self.settings.call_layouts.get(room_id))
            .is_some_and(|layout| layout.is_pinned(&tile_key));
        let own = id == self.room.own_id;
        let has_stream_controls = is_stream && rect.width() >= 200.0 && rect.height() >= 84.0;
        let show_stream_audio = has_stream_controls && !own && self.players.contains_key(&id);
        let in_window = is_stream && self.is_stream_in_window(&id);
        let show_watch = is_stream
            && !own
            && !in_window
            && !self.players.contains_key(&id)
            && rect.width() >= 180.0
            && rect.height() >= 140.0;
        let show_connecting = is_stream
            && (own || self.players.contains_key(&id))
            && !in_window
            && !self.frames.contains_key(&id)
            && rect.height() >= 140.0;
        let status_area = (show_watch || show_connecting).then(|| {
            let width = (rect.width() - 16.0).clamp(1.0, 220.0);
            let footer = if pinned { 59.0 } else { name_height + 10.0 };
            egui::Rect::from_min_size(
                egui::pos2(rect.center().x - width / 2.0, rect.bottom() - footer - 28.0),
                egui::vec2(width, 28.0),
            )
        });
        let window_action = if in_window {
            tr!(show_stream_window)
        } else {
            tr!(open_in_separate_window)
        };
        let response = interface.interact(
            rect,
            egui::Id::new(("calltile", &id, is_stream)),
            egui::Sense::click(),
        );
        let talk = self.active_talk_shortcut();
        let can_manage_access = self.is_room_creator();
        menu::on_widget(&response, talk, |interface| {
            self.call_tile_menu(interface, &tile_key, visible_tiles);
            if let Some(action) = super::room_delegations::member_management_button(
                interface,
                &self.room,
                &member,
                can_manage_access,
            ) {
                self.actions.push(action);
            }
            if !own && super::room_access::revoke_button(interface, &member, can_manage_access) {
                self.actions.push(Action::SetMemberAccess {
                    member: member.address.id,
                    revoked: true,
                });
            }
            if !is_stream && !own {
                interface.separator();
                if voice_volume_controls(interface, &mut self.settings.voice_volumes, &id) {
                    self.actions.push(Action::VoiceVolume(id.clone()));
                }
            }
            if is_stream {
                interface.separator();
                self.stream_viewers_menu(interface, &member);
                if interface.button(window_action).clicked() {
                    self.actions.push(Action::OpenStreamWindow(id.clone()));
                    interface.close();
                }
                if !in_window && interface.button(tr!(enlarge_stream)).clicked() {
                    self.actions.push(Action::Focus(id.clone()));
                    interface.close();
                }
                if own && interface.button(tr!(hide_stream_locally)).clicked() {
                    self.actions.push(Action::ToggleOwnStream);
                    interface.close();
                }
                if !own
                    && self.players.contains_key(&id)
                    && interface.button(tr!(stop_watching)).clicked()
                {
                    self.actions.push(Action::StopWatch(id.clone()));
                    interface.close();
                }
            }
        });
        interface
            .painter()
            .rect_filled(rect, 7.0, Color32::from_rgb(37, 39, 46));
        if in_window {
            interface.painter().with_clip_rect(rect.shrink(4.0)).text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr!(in_a_separate_window),
                egui::FontId::proportional(13.0),
                text_color(),
            );
        } else if is_stream
            && let Some(frame) = self.frames.get(&id)
            && let Some(renderer) = self.renderers.get(&id)
        {
            renderer.show_fitted(interface, frame.clone(), rect);
        } else if let Some(avatar) =
            placeholder_avatar_rect(rect, name_height, is_stream, pinned, status_area)
        {
            self.room.avatars.paint_at(
                interface.painter(),
                avatar,
                &member.name,
                &id,
                member.presence.speaking,
            );
        }
        if member.presence.speaking && !is_stream {
            interface.painter().rect_stroke(
                rect,
                7.0,
                Stroke::new(2.0, success_color()),
                egui::StrokeKind::Inside,
            );
        }
        let name = if own {
            tr!(you, member.name)
        } else {
            member.name.clone()
        };
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                if is_stream {
                    egui::WidgetType::Button
                } else {
                    egui::WidgetType::Other
                },
                response.enabled(),
                format!(
                    "{} · {name}",
                    if is_stream {
                        tr!(stream)
                    } else {
                        tr!(call_participant)
                    }
                ),
            )
        });
        keyboard::focus_outline(interface, &response, 7.0, accent_color());
        let audio_space = if show_stream_audio {
            STREAM_AUDIO_WIDTH + STREAM_CONTROL_GAP
        } else {
            0.0
        };
        let footer_buttons = if has_stream_controls {
            6.0 + STREAM_BUTTON_SIZE + STREAM_CONTROL_GAP + audio_space
        } else {
            0.0
        };
        let label = egui::Rect::from_min_size(
            rect.left_bottom() + egui::vec2(4.0, -name_height - 4.0),
            egui::vec2(
                (name.chars().count() as f32 * 7.0 + 16.0)
                    .min((rect.width() - 8.0 - footer_buttons).max(1.0)),
                name_height,
            ),
        );
        // A tooltip covering the whole stream also claims the statistics
        // overlay, preventing its detailed counters from opening.
        let response = if !is_stream || interface.rect_contains_pointer(label) {
            response.on_hover_text(&name)
        } else {
            response
        };
        if rect.height() >= 24.0 && rect.width() >= 24.0 {
            controls::badge(
                interface.painter(),
                label,
                &name,
                Color32::from_black_alpha(170),
            );
        }
        if pinned && rect.width() >= 120.0 && rect.height() >= 90.0 {
            controls::badge(
                interface.painter(),
                egui::Rect::from_min_size(
                    rect.left_bottom() + egui::vec2(8.0, -55.0),
                    egui::vec2(88.0, 20.0),
                ),
                tr!(pinned),
                Color32::from_black_alpha(170),
            );
        }
        if is_stream {
            if rect.width() >= 100.0 && rect.height() >= 70.0 {
                controls::badge(
                    interface.painter(),
                    egui::Rect::from_min_size(
                        rect.right_top() + egui::vec2(-78.0, 8.0),
                        egui::vec2(70.0, 18.0),
                    ),
                    tr!(live),
                    danger_color(),
                );
            } else {
                interface.painter().circle_filled(
                    rect.right_top() + egui::vec2(-7.0, 7.0),
                    3.0,
                    danger_color(),
                );
            }
            if rect.width() >= 160.0 && rect.height() >= 84.0 {
                let menu_area = egui::Rect::from_min_size(
                    rect.right_top() + egui::vec2(-102.0, 31.0),
                    egui::vec2(94.0, 22.0),
                );
                interface.scope_builder(
                    egui::UiBuilder::new()
                        .id_salt(("stream_viewers", &id))
                        .max_rect(menu_area)
                        .layout(egui::Layout::top_down(egui::Align::RIGHT)),
                    |interface| self.stream_viewers_menu(interface, &member),
                );
            }
            let statistics = if own {
                self.sharing.as_ref().map(|sharing| &sharing.stats)
            } else {
                self.players.get(&id).map(|player| &player.stats)
            };
            if let Some(statistics) = statistics
                && rect.width() >= 220.0
                && rect.height() >= 110.0
            {
                let area = egui::Rect::from_min_size(
                    rect.left_top() + egui::vec2(8.0, 8.0),
                    egui::vec2(
                        (rect.width() - 100.0).max(1.0),
                        if own { 22.0 } else { 38.0 },
                    ),
                );
                let painter = interface.painter().with_clip_rect(area);
                painter.rect_filled(area, 4.0, Color32::from_black_alpha(170));
                painter.text(
                    area.left_top() + egui::vec2(4.0, 3.0),
                    egui::Align2::LEFT_TOP,
                    if own {
                        statistics.label()
                    } else {
                        statistics.viewer_label(member.presence.stream_target_bps)
                    },
                    egui::FontId::proportional(10.0),
                    text_color(),
                );
                let statistics_button = interface.interact(
                    area,
                    egui::Id::new(("stream_statistics", &id)),
                    egui::Sense::click(),
                );
                statistics_button.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        tr!(stream_statistics),
                    )
                });
                let statistics_button = statistics_button.on_hover_ui(|interface| {
                    if !own {
                        interface.label(crate::media::video::StreamStatistics::source_rates_label(
                            member.presence.stream_target_bps,
                            member.presence.stream_encoded_bps,
                            member.presence.stream_encoded_fps,
                            member.presence.stream_captured_fps,
                        ));
                    }
                    if !own && let Some(pressure) = &member.presence.stream_pressure {
                        interface.label(pressure.label());
                    }
                    if !own && let Some(stages) = member.presence.stream_source_stages {
                        interface.label(stages.label());
                    }
                    interface.label(statistics.details(own));
                });
                keyboard::focus_outline(interface, &statistics_button, 4.0, accent_color());
                menu::button(
                    &statistics_button,
                    egui::Popup::menu(&statistics_button)
                        .width(600.0)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                    |interface| {
                        interface.label(egui::RichText::new(tr!(stream_statistics)).strong());
                        interface.separator();
                        if !own {
                            interface.label(
                                crate::media::video::StreamStatistics::source_rates_label(
                                    member.presence.stream_target_bps,
                                    member.presence.stream_encoded_bps,
                                    member.presence.stream_encoded_fps,
                                    member.presence.stream_captured_fps,
                                ),
                            );
                        }
                        if !own && let Some(pressure) = &member.presence.stream_pressure {
                            interface.label(pressure.label());
                        }
                        if !own && let Some(stages) = member.presence.stream_source_stages {
                            interface.label(stages.label());
                        }
                        interface.label(statistics.details(own));
                        if !own
                            && let Some(audio) = self
                                .call
                                .audio
                                .as_ref()
                                .and_then(|audio| audio.screen_audio_statistics(&id))
                        {
                            interface.label(audio.label());
                        }
                        self.draw_viewer_stream_stats(interface, &member, own);
                        if interface.button(tr!(close)).clicked() {
                            interface.close();
                        }
                    },
                );
            }
            if let Some(area) = status_area {
                if show_watch {
                    if interface
                        .put(area, egui::Button::new(tr!(watch_stream)).truncate())
                        .clicked()
                    {
                        self.actions.push(Action::Watch(id.clone()));
                    }
                } else {
                    interface.painter().with_clip_rect(area).text(
                        area.center(),
                        egui::Align2::CENTER_CENTER,
                        tr!(connecting),
                        egui::FontId::proportional(12.0),
                        text_color(),
                    );
                }
            }
            if has_stream_controls {
                let button_area = egui::Rect::from_min_size(
                    rect.right_bottom() + egui::vec2(-footer_buttons, -42.0),
                    Vec2::splat(STREAM_BUTTON_SIZE),
                );
                interface.scope_builder(
                    egui::UiBuilder::new()
                        .id_salt(("stream_window", &id))
                        .max_rect(button_area),
                    |interface| {
                        if controls::icon_button(interface, Icon::PopOut, in_window, window_action)
                            .clicked()
                        {
                            self.actions.push(Action::OpenStreamWindow(id.clone()));
                        }
                    },
                );
            }
            if show_stream_audio {
                let area = egui::Rect::from_min_size(
                    rect.right_bottom() + egui::vec2(-10.0 - STREAM_AUDIO_WIDTH, -42.0),
                    egui::vec2(STREAM_AUDIO_WIDTH, STREAM_BUTTON_SIZE),
                );
                let mut volume = self
                    .settings
                    .stream_volumes
                    .get(&id)
                    .cloned()
                    .unwrap_or_default();
                interface.push_id(("stream_audio", &id), |interface| {
                    if stream_audio_controls(interface, area, &mut volume) {
                        self.actions.push(Action::StreamVolume(id.clone(), volume));
                    }
                });
            }
            let keyboard_activate =
                response.clicked() && !response.clicked_by(egui::PointerButton::Primary);
            if response.double_clicked() || keyboard_activate {
                self.actions.push(if in_window {
                    Action::OpenStreamWindow(id)
                } else if keyboard_activate && !own && !self.players.contains_key(&id) {
                    Action::Watch(id)
                } else {
                    Action::Focus(id)
                });
            }
        }
    }

    fn call_tile_menu(
        &mut self,
        interface: &mut egui::Ui,
        key: &super::call_layout::TileKey,
        visible: &[super::call_layout::TileKey],
    ) {
        let Some(room_id) = &self.room.id else {
            return;
        };
        let layout = self
            .settings
            .call_layouts
            .entry(room_id.clone())
            .or_default();
        let pinned = layout.is_pinned(key);
        let mut changed = false;
        if interface
            .button(if pinned {
                tr!(unpin_tile)
            } else {
                tr!(pin_tile)
            })
            .clicked()
        {
            layout.toggle_pin(key.clone(), visible);
            changed = true;
        }
        if let Some(position) = visible.iter().position(|candidate| candidate == key) {
            for (label, neighbour) in [
                (
                    tr!(move_earlier),
                    position.checked_sub(1).and_then(|index| visible.get(index)),
                ),
                (tr!(move_later), visible.get(position + 1)),
            ] {
                let neighbour = neighbour.filter(|neighbour| layout.is_pinned(neighbour) == pinned);
                if interface
                    .add_enabled(neighbour.is_some(), egui::Button::new(label))
                    .clicked()
                    && let Some(neighbour) = neighbour
                {
                    changed |= layout.move_relative(key, neighbour, visible);
                }
            }
        }
        if interface.button(tr!(reset_room_tile_order)).clicked() {
            self.settings.call_layouts.remove(room_id);
            changed = true;
        }
        if changed {
            self.settings_changed_at = Some(std::time::Instant::now());
            interface.close();
        }
    }

    pub(super) fn outgoing_call_dialog(&mut self, context: &egui::Context) {
        if self.call.outgoing_calls.entries.is_empty() {
            return;
        }
        crate::ui::dialog::window(context, tr!(call_invites))
            .id(egui::Id::new("outgoing_call_invites"))
            .default_width(360.0)
            .anchor(egui::Align2::RIGHT_TOP, [-18.0, 70.0])
            .resizable(false)
            .show(context, |interface| {
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(interface, |interface| {
                        for (target, call) in &self.call.outgoing_calls.entries {
                            interface.label(RichText::new(&call.name).strong());
                            interface.label(RichText::new(call.phase.label()).color(
                                match call.phase {
                                    CallPhase::Accepted => success_color(),
                                    CallPhase::Unreachable => danger_color(),
                                    _ => text_color(),
                                },
                            ));
                            if call.phase.active() {
                                if interface.small_button(tr!(cancel_invite)).clicked() {
                                    self.actions.push(Action::CancelInvitation(target.clone()));
                                }
                            } else if interface.small_button(tr!(hide)).clicked() {
                                self.actions.push(Action::DismissInvitation(target.clone()));
                            }
                            interface.separator();
                        }
                    });
            });
    }

    pub(super) fn incoming_dialogs(&mut self, context: &egui::Context) {
        self.draw_friend_request_dialog(context);
        if let Some(call) = &self.call.incoming_call {
            let name = call.name.clone();
            let channel = call.voice_channel.label();
            let room = call
                .invite
                .as_ref()
                .map(|source_index| source_index.name.clone())
                .unwrap_or_else(|| self.room.name.clone());
            crate::ui::dialog::window(context, tr!(incoming_call_2))
                .id(egui::Id::new("incoming_call"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .default_width(380.0)
                .show(context, |interface| {
                    interface.vertical_centered(|interface| {
                        controls::avatar(interface, &name, &name, 72.0, false);
                        interface.heading(&name);
                        interface.label(tr!(invites_you_to, room = room, channel = channel));
                        if self.call.in_voice {
                            interface.label(tr!(accepting_will_end_your_current_voice_session));
                        }
                        interface.add_space(14.0);
                        interface.horizontal(|interface| {
                            if interface
                                .add(egui::Button::new(tr!(accept)).fill(success_color()))
                                .clicked()
                            {
                                self.actions.push(Action::AcceptCall);
                            }
                            if interface
                                .add(egui::Button::new(tr!(decline)).fill(danger_color()))
                                .clicked()
                            {
                                self.actions.push(Action::DeclineCall);
                            }
                        });
                    });
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_audio_controls_change_volume_and_mute_without_opening_the_tile_menu() {
        let context = egui::Context::default();
        let tile = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(240.0, 135.0));
        let area = egui::Rect::from_min_size(
            tile.right_bottom() + egui::vec2(-10.0 - STREAM_AUDIO_WIDTH, -42.0),
            egui::vec2(STREAM_AUDIO_WIDTH, STREAM_BUTTON_SIZE),
        );
        let mut volume = StreamVolume::default();
        let mut draw = |events| {
            let mut tile_menu_opened = false;
            let mut changed = false;
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |interface| {
                    let tile =
                        interface.interact(tile, egui::Id::new("tile"), egui::Sense::click());
                    menu::on_widget(&tile, None, |_| tile_menu_opened = true);
                    changed |= stream_audio_controls(interface, area, &mut volume);
                },
            );
            output.textures_delta.clear();
            (changed, tile_menu_opened, volume.clone())
        };
        let speaker = egui::pos2(area.left() + STREAM_BUTTON_SIZE / 2.0, area.center().y);
        let slider_right = egui::pos2(area.right() - 8.0, area.center().y);
        let pointer = |pos, button, pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        draw(Vec::new());
        for pressed in [true, false] {
            let (changed, menu_opened, _) =
                draw(pointer(speaker, egui::PointerButton::Secondary, pressed));
            assert!(!changed && !menu_opened);
        }
        draw(pointer(speaker, egui::PointerButton::Primary, true));
        let (changed, _, muted) = draw(pointer(speaker, egui::PointerButton::Primary, false));
        assert!(changed && muted.muted);
        draw(pointer(slider_right, egui::PointerButton::Primary, true));
        let (_, _, louder) = draw(pointer(slider_right, egui::PointerButton::Primary, false));
        assert!(louder.muted);
        assert!(louder.volume > 1.5 && louder.volume <= 2.0);

        let mut settings = super::super::Settings::default();
        settings
            .stream_volumes
            .insert("peer".into(), louder.clone());
        let restored: super::super::Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        let saved = &restored.stream_volumes["peer"];
        assert!(saved.muted);
        assert_eq!(saved.volume, louder.volume);
        assert!(!restored.stream_volumes.contains_key("another peer"));
    }

    #[test]
    fn call_toolbar_centers_the_button_group_and_wraps_at_narrow_widths() {
        for width in [180.0, 720.0] {
            let context = egui::Context::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 200.0));
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |interface| {
                    let buttons = centered_call_toolbar(interface, |row| {
                        [52.0, 52.0, 52.0, 52.0, 52.0]
                            .map(|width| row.add_sized([width, 30.0], egui::Button::new("•")).rect)
                    });
                    let bounds = buttons.into_iter().reduce(egui::Rect::union).unwrap();
                    assert!(
                        (bounds.center().x - screen.center().x).abs() <= 1.0,
                        "Group at {bounds:?} is not centered in {screen:?}"
                    );
                    assert!(screen.contains_rect(bounds));
                    assert_eq!(buttons[0].top() < buttons[4].top(), width == 180.0);
                },
            );
            output.textures_delta.clear();
        }
    }

    #[test]
    fn waiting_stream_avatars_leave_room_for_badges_viewers_and_names() {
        let small = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(160.0, 90.0));
        assert!(placeholder_avatar_rect(small, 23.0, true, false, None).is_none());
        for dimensions in [[110.0, 62.0], [220.0, 125.0], [500.0, 280.0]] {
            let rect = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), dimensions.into());
            let name_height = if rect.height() < 70.0 { 16.0 } else { 23.0 };
            for pinned in [false, true] {
                let status_area = (rect.height() >= 140.0).then(|| {
                    egui::Rect::from_center_size(
                        egui::pos2(rect.center().x, rect.bottom() - 74.0),
                        egui::vec2(150.0, 28.0),
                    )
                });
                if let Some(avatar) =
                    placeholder_avatar_rect(rect, name_height, true, pinned, status_area)
                {
                    let ring = avatar.expand(4.5);
                    assert!(rect.contains_rect(ring));
                    let name = egui::Rect::from_min_max(
                        egui::pos2(rect.left(), rect.bottom() - name_height - 4.0),
                        rect.max,
                    );
                    assert!(!ring.intersects(name));
                    assert!(status_area.is_none_or(|area| !ring.intersects(area)));
                    if rect.width() >= 160.0 && rect.height() >= 84.0 {
                        let badges = egui::Rect::from_min_size(
                            rect.right_top() + egui::vec2(-102.0, 8.0),
                            egui::vec2(94.0, 45.0),
                        );
                        assert!(!ring.intersects(badges));
                    }
                    if pinned && rect.width() >= 120.0 && rect.height() >= 90.0 {
                        let badge = egui::Rect::from_min_size(
                            rect.left_bottom() + egui::vec2(8.0, -55.0),
                            egui::vec2(88.0, 20.0),
                        );
                        assert!(!ring.intersects(badge));
                    }
                }
            }
        }
    }
}
