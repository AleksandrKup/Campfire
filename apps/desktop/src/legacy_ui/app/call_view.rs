use super::call_layout::collect_call_tiles;
use super::call_presentation::Message;
use super::people::voice_volume_controls;
use super::viewer_stream_stats::{
    pressure_label, source_rates_label, statistics_details, summary_label, viewer_label,
};
use super::{Action, Campfire, Tile};
use crate::call_states::CallPhase;
use crate::localization::tr;
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::{self, menu};
use crate::ui::theme::{accent_color, danger_color, muted_text_color, success_color, text_color};
use eframe::egui::{self, Color32, RichText, Stroke, Vec2};

fn call_phase_label(phase: CallPhase) -> &'static str {
    match phase {
        CallPhase::Preparing => tr!(connecting_2),
        CallPhase::Ringing => tr!(calling),
        CallPhase::Accepted => tr!(accepted),
        CallPhase::Declined => tr!(declined),
        CallPhase::Busy => tr!(busy),
        CallPhase::Expired => tr!(timed_out),
        CallPhase::Cancelled => tr!(invite_canceled),
        CallPhase::Unreachable => tr!(unavailable),
    }
}

fn placeholder_avatar_rect(
    rect: egui::Rect,
    name_height: f32,
    stream: bool,
    pinned: bool,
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
    let available = egui::Rect::from_min_max(
        rect.min + egui::vec2(6.0, top),
        rect.max - egui::vec2(6.0, bottom),
    );
    let size = (rect.height() * 0.3)
        .clamp(8.0, 90.0)
        .min(available.height() - 10.0)
        .min(available.width() - 10.0);
    (size >= 8.0).then(|| egui::Rect::from_center_size(available.center(), Vec2::splat(size)))
}

impl Campfire {
    pub(super) fn update_call_presentation(&mut self, message: Message<'_>) {
        if let Some(effect) = self.call_presentation.update(message) {
            if effect.reveal_controls {
                self.fullscreen_controls.reveal(std::time::Instant::now());
            }
            self.context
                .send_viewport_cmd(egui::ViewportCommand::Fullscreen(effect.enabled));
        }
    }

    pub(super) fn call_controls(&mut self, interface: &mut egui::Ui) {
        interface.horizontal_wrapped(|interface| {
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
                if self.call_presentation.is_fullscreen() {
                    tr!(exit_full_screen)
                } else {
                    tr!(full_screen)
                },
            )
            .clicked()
            {
                self.actions.push(Action::ToggleFull);
            }
            if self.call_presentation.focused_stream().is_some()
                && interface.button(tr!(show_all)).clicked()
            {
                self.update_call_presentation(Message::ClearFocus);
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
        if let Some(focus) = self.call_presentation.focused_stream() {
            tiles.retain(
                |tile| matches!(tile, Tile::Stream(member) if member.address.id.to_string() == focus),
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
                            crate::ui::voice_channels::channel_label(self.call.voice_channel)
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
        let in_window = is_stream && self.is_stream_in_window(&id);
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
                    && self.playback.is_watching(&id)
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
        } else {
            let showing_video = is_stream
                && self
                    .video_presentation
                    .draw_tile(&self.playback, &id, interface, rect);
            if !showing_video
                && let Some(avatar) = placeholder_avatar_rect(rect, name_height, is_stream, pinned)
            {
                self.room.avatars.paint_at(
                    interface.painter(),
                    avatar,
                    &member.name,
                    &id,
                    member.presence.speaking,
                );
            }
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
        let footer_buttons = if is_stream && rect.width() >= 200.0 && rect.height() >= 84.0 {
            if !own && self.playback.is_watching(&id) {
                82.0
            } else {
                44.0
            }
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
                self.sharing.as_ref().map(|sharing| sharing.statistics())
            } else {
                self.playback.source(&id).map(|player| player.statistics())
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
                        summary_label(statistics.summary())
                    } else {
                        viewer_label(statistics, member.presence.stream_target_bps)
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
                        interface.label(source_rates_label(
                            member.presence.stream_target_bps,
                            member.presence.stream_encoded_bps,
                            member.presence.stream_encoded_fps,
                        ));
                    }
                    if !own && let Some(pressure) = &member.presence.stream_pressure {
                        interface.label(pressure_label(pressure));
                    }
                    interface.label(statistics_details(statistics, own));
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
                            interface.label(source_rates_label(
                                member.presence.stream_target_bps,
                                member.presence.stream_encoded_bps,
                                member.presence.stream_encoded_fps,
                            ));
                        }
                        if !own && let Some(pressure) = &member.presence.stream_pressure {
                            interface.label(pressure_label(pressure));
                        }
                        interface.label(statistics_details(statistics, own));
                        self.draw_viewer_stream_stats(interface, &member, own);
                        if interface.button(tr!(close)).clicked() {
                            interface.close();
                        }
                    },
                );
            }
            if !own
                && !self.playback.is_watching(&id)
                && rect.width() >= 180.0
                && rect.height() >= 140.0
            {
                interface.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_center_size(
                            rect.center() + egui::vec2(0.0, 24.0),
                            egui::vec2(150.0, 28.0),
                        ))
                        .layout(egui::Layout::top_down(egui::Align::Center)),
                    |interface| {
                        if interface.button(tr!(watch_stream)).clicked() {
                            self.actions.push(Action::Watch(id.clone()));
                        }
                    },
                );
            } else if (own || self.playback.is_watching(&id))
                && !in_window
                && !self.playback.has_frame(&id)
                && rect.height() >= 140.0
            {
                interface.painter().text(
                    rect.center() + egui::vec2(0.0, 55.0),
                    egui::Align2::CENTER_CENTER,
                    tr!(connecting),
                    egui::FontId::proportional(12.0),
                    text_color(),
                );
            }
            if rect.width() >= 200.0 && rect.height() >= 84.0 {
                let horizontal_offset = if !own && self.playback.is_watching(&id) {
                    -82.0
                } else {
                    -44.0
                };
                let button_area = egui::Rect::from_min_size(
                    rect.right_bottom() + egui::vec2(horizontal_offset, -42.0),
                    Vec2::splat(34.0),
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
            if !own
                && self.playback.is_watching(&id)
                && rect.width() >= 200.0
                && rect.height() >= 84.0
            {
                let muted = self
                    .settings
                    .stream_volumes
                    .get(&id)
                    .is_some_and(|volume_settings| volume_settings.muted);
                interface.scope_builder(
                    egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                        rect.right_bottom() + egui::vec2(-44.0, -42.0),
                        Vec2::splat(34.0),
                    )),
                    |interface| {
                        let button = controls::icon_button(
                            interface,
                            Icon::Sound,
                            muted,
                            tr!(stream_audio_right_click_or_press_shift_f10_for),
                        );
                        if button.clicked() {
                            self.actions.push(Action::StreamMute(id.clone()));
                        }
                        menu::on_widget(&button, talk, |interface| {
                            let volume =
                                self.settings.stream_volumes.entry(id.clone()).or_default();
                            if interface.checkbox(&mut volume.muted, tr!(muted)).changed()
                                || interface
                                    .add(
                                        egui::Slider::new(&mut volume.volume, 0.0..=2.0)
                                            .text(tr!(volume)),
                                    )
                                    .changed()
                            {
                                self.actions.push(Action::StreamVolume(id.clone()));
                            }
                        });
                    },
                );
            }
            let keyboard_activate =
                response.clicked() && !response.clicked_by(egui::PointerButton::Primary);
            if response.double_clicked() || keyboard_activate {
                self.actions.push(if in_window {
                    Action::OpenStreamWindow(id)
                } else if keyboard_activate && !own && !self.playback.is_watching(&id) {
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
        if self.call.outgoing_calls.is_empty() {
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
                        for (target, call) in self.call.outgoing_calls.iter() {
                            interface.label(RichText::new(&call.name).strong());
                            interface.label(RichText::new(call_phase_label(call.phase)).color(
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
            let channel = crate::ui::voice_channels::channel_label(call.voice_channel);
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
    fn waiting_stream_avatars_leave_room_for_badges_viewers_and_names() {
        let small = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(160.0, 90.0));
        assert!(placeholder_avatar_rect(small, 23.0, true, false).is_none());
        for dimensions in [[110.0, 62.0], [220.0, 125.0], [500.0, 280.0]] {
            let rect = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), dimensions.into());
            let name_height = if rect.height() < 70.0 { 16.0 } else { 23.0 };
            for pinned in [false, true] {
                if let Some(avatar) = placeholder_avatar_rect(rect, name_height, true, pinned) {
                    let ring = avatar.expand(4.5);
                    assert!(rect.contains_rect(ring));
                    let name = egui::Rect::from_min_max(
                        egui::pos2(rect.left(), rect.bottom() - name_height - 4.0),
                        rect.max,
                    );
                    assert!(!ring.intersects(name));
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
