use super::{Action, Campfire};
use crate::localization::tr;
use crate::ui::keyboard::{self, Panel};
use eframe::egui::{self, Color32, Vec2};
use std::time::{Duration, Instant};

impl eframe::App for Campfire {
    #[cfg(windows)]
    fn raw_input_hook(&mut self, _context: &egui::Context, input: &mut egui::RawInput) {
        if self
            .global_shortcuts
            .as_ref()
            .is_ok_and(|registration| registration.take_paste_press())
            && !input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Paste(_)))
        {
            input.events.push(egui::Event::Key {
                key: egui::Key::V,
                physical_key: Some(egui::Key::V),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers {
                    ctrl: true,
                    command: true,
                    ..Default::default()
                },
            });
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Main panels paint their own background; transparent child viewports
        // need an empty surface so the overlay opacity stays meaningful.
        [0.0; 4]
    }

    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        if self.chat.video_previews.player_is_open()
            && context.input(|input| {
                let viewport = input.viewport();
                viewport.close_requested()
                    || viewport.visible() == Some(false)
                    || viewport.minimized == Some(true)
            })
        {
            self.chat.video_previews.close_player();
        }
        self.poll_network_resume();
        self.poll_global_shortcuts(context);
        self.poll_avatar_selection();
        if !self.settings_dialog
            || self.call.in_voice
            || context.input(|input| input.viewport().close_requested())
            || self.microphone_check.as_ref().is_some_and(|check| {
                !check.uses_devices(&self.settings.input_device, &self.settings.output_device)
            })
        {
            self.microphone_check.take();
        }
        if let Some(check) = &mut self.microphone_check {
            if check.take_clipped() {
                self.last_microphone_clip = Some(Instant::now());
            }
            match check.poll() {
                Ok(true) => {}
                Ok(false) => {
                    self.microphone_check.take();
                    self.status = tr!(microphone_test_finished).into();
                }
                Err(error) => {
                    self.microphone_check.take();
                    self.status = tr!(microphone_test_2, error = error);
                }
            }
        }
        let desktop_actions = self
            .desktop
            .as_ref()
            .map(|desktop| desktop.actions())
            .unwrap_or_default();
        for action in desktop_actions {
            match action {
                crate::desktop_integration::DesktopAction::Show => {
                    context.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    context.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    context.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                crate::desktop_integration::DesktopAction::Exit => {
                    self.exiting = true;
                    if !context.input(|input| input.viewport().close_requested()) {
                        context.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                crate::desktop_integration::DesktopAction::ToggleStartup => {
                    if let Err(error) = crate::desktop_integration::set_startup(
                        !crate::desktop_integration::startup_enabled(),
                    ) {
                        self.status = tr!(could_not_change_startup_settings, error = error);
                    }
                }
            }
        }
        if context.input(|input| input.viewport().close_requested())
            && !self.exiting
            && self.settings.close_to_tray
            && self
                .desktop
                .as_ref()
                .is_some_and(|desktop| desktop.can_minimize())
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            context.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.window_preferences.flush();
            self.save_settings();
        }
        if !self.window_preferences.restore_mode(context) {
            #[cfg(windows)]
            self.window_preferences.observe(_frame, self.fullscreen);
            #[cfg(target_os = "linux")]
            self.window_preferences.observe(context, self.fullscreen);
        }
        if self
            .settings_changed_at
            .is_some_and(|changed| changed.elapsed() >= Duration::from_millis(500))
        {
            self.settings_changed_at = None;
            self.save_settings();
        }
        self.poll_storage_usage();
        self.dismiss_suppressed_notification();
        self.poll_game_activity();
        self.poll_events(context);
        self.poll_friend_notifications();
        self.poll_automatic_images();
        self.poll_portable_update();
        self.poll_message_changes();
        self.poll_friend_requests();
        self.refresh_overlay_monitors(_frame);
        self.update_game_overlay(context);
        context.request_repaint_after(Duration::from_millis(
            if !self.players.is_empty() || self.sharing.is_some() || self.pending_share.is_some() {
                8
            } else if self.call.in_voice || self.microphone_check.is_some() {
                10
            } else {
                100
            },
        ));
    }
    fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Select frames only for a UI pass, after processing network and chat events.
        self.prepare_video_paint(interface.ctx());
        if interface.input(|input| {
            input.viewport().visible() == Some(false) || input.viewport().minimized == Some(true)
        }) {
            self.chat.video_previews.close_player();
            // Eframe still services a hidden parent while a child is visible.
            // Keep the child viewport tree alive without rebuilding main panels.
            self.draw_stream_window(interface.ctx());
            self.draw_game_overlay(interface.ctx());
            return;
        }
        #[cfg(test)]
        {
            self.main_ui_frames += 1;
        }
        let panel_direction = self.handle_application_shortcuts(interface);
        let room = self
            .room
            .id
            .as_deref()
            .filter(|_| self.room.handle.is_some())
            .map(|room_id| (room_id, self.room.name.as_str(), self.chat.channel));
        let room_chat_visible = !self.fullscreen
            && !self.friends_page
            && self.call_chat_is_visible()
            && !self.direct_chat.is_open()
            && !self.settings_dialog
            && !self.room_dialog
            && !self.share_dialog
            && !self.chat.attachments.is_open()
            && !self.chat.attachments.image_viewer_is_open()
            && !self.chat.history_search.is_open()
            && !self.all_history.is_open()
            && !self.chat.pinned_messages_open
            && !self.message_changes.has_dialog();
        let chat_accepts_files = room.is_some() && room_chat_visible;
        if let Some(status) = self
            .file_drop
            .receive(interface.ctx(), room, room_chat_visible)
        {
            self.status = status;
        }
        if !self.missed_calls_dialog
            && self.call.selection.is_none()
            && self.contact_removal.is_none()
            && self.friend_request.is_none()
            && !self.settings_dialog
            && !self.room_dialog
            && self.profile_card.is_none()
            && !self.chat.history_search.is_open()
            && !self.chat.attachments.is_open()
            && !self.chat.attachments.image_viewer_is_open()
            && !self.chat.pinned_messages_open
            && self.room.admission_requests.is_empty()
            && !self.chat.video_previews.player_is_open()
            && !egui::Popup::is_any_open(interface.ctx())
            && interface.input(|input_state| input_state.key_pressed(egui::Key::Escape))
            && !self.chat.media_picker.close_panel()
            && self.chat.reply_to.take().is_none()
        {
            if self.fullscreen {
                self.actions.push(Action::ToggleFull);
            } else {
                self.focus = None;
                self.close_share_dialog();
                self.invite_dialog = false;
            }
        }
        if self.fullscreen {
            let (activity, hovering_toolbar, pointer_held) = interface.input(|input| {
                (
                    input.pointer.delta() != Vec2::ZERO
                        || input.pointer.any_pressed()
                        || input.events.iter().any(|event| {
                            matches!(
                                event,
                                egui::Event::Key { pressed: true, .. }
                                    | egui::Event::Text(_)
                                    | egui::Event::MouseWheel { .. }
                            )
                        }),
                    input.pointer.hover_pos().is_some_and(|position| {
                        self.fullscreen_controls
                            .toolbar_rectangle
                            .is_some_and(|rectangle| rectangle.contains(position))
                    }),
                    input.pointer.any_down(),
                )
            });
            let keep_visible = hovering_toolbar
                || pointer_held
                || egui::Popup::is_any_open(interface.ctx())
                || interface.ctx().egui_wants_keyboard_input()
                || self.share_dialog
                || self.settings_dialog
                || self.message_changes.has_dialog()
                || self.profile_card.is_some()
                || self.invite_dialog
                || self.room_dialog
                || self.file_drop.pending.is_some()
                || self.chat.history_search.is_open()
                || self.all_history.is_open()
                || self.chat.attachments.is_open()
                || self.chat.pinned_messages_open
                || self.call.incoming_call.is_some()
                || self.call.selection.is_some()
                || self.friend_request.is_some()
                || self.contact_removal.is_some();
            let controls_visible =
                self.fullscreen_controls
                    .visible(Instant::now(), activity, keep_visible);
            let toolbar_height = self
                .fullscreen_controls
                .toolbar_rectangle
                .map_or(72.0, |rect| (rect.height() + 14.0).max(72.0));
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(10))
                .show(interface, |interface| {
                    let size = interface.available_size();
                    self.draw_call_stage(interface, Vec2::new(size.x, size.y - toolbar_height));
                });
            if controls_visible {
                let toolbar = egui::Area::new(egui::Id::new("full_controls"))
                    .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -14.0])
                    .order(egui::Order::Foreground)
                    .movable(false)
                    .show(interface.ctx(), |interface| {
                        egui::Frame::new()
                            .fill(Color32::from_black_alpha(225))
                            .corner_radius(10)
                            .inner_margin(10)
                            .show(interface, |interface| {
                                let available = interface.ctx().content_rect().width();
                                interface.set_width((available - 24.0).clamp(1.0, 720.0));
                                self.call_controls(interface);
                            });
                    });
                self.fullscreen_controls.toolbar_rectangle = Some(toolbar.response.rect);
            } else if interface.input(|input| input.pointer.hover_pos().is_some()) {
                interface.ctx().set_cursor_icon(egui::CursorIcon::None);
            }
        } else {
            let rail_rectangle = self.draw_room_rail(interface);
            let show_members =
                self.settings.show_members && self.room.id.is_some() && !self.friends_page;
            let (channel_rectangle, channel_maximum) =
                self.draw_channel_sidebar(interface, show_members);
            let members = show_members.then(|| self.member_list(interface));
            let content_rectangle = self.main_content(interface);
            self.resize_sidebar(interface, channel_rectangle, channel_maximum, true);
            if let Some((rectangle, maximum)) = members {
                self.resize_sidebar(interface, rectangle, maximum, false);
            }
            if let Some(direction) = panel_direction {
                let mut panels = vec![
                    (Panel::Rooms, rail_rectangle),
                    (Panel::Channels, channel_rectangle),
                    (Panel::Content, content_rectangle),
                ];
                if let Some((rectangle, _)) = members {
                    panels.push((Panel::Members, rectangle));
                }
                keyboard::cycle_panels(interface.ctx(), direction, &panels);
            }
        }
        self.dialogs(interface.ctx());
        self.draw_direct_chat(interface.ctx());
        if !self.settings_dialog
            && !self.room_dialog
            && !self.message_changes.has_dialog()
            && !self.invite_dialog
            && !self.share_dialog
            && self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.file_drop.pending.is_none()
            && !self.chat.attachments.is_open()
            && !self.chat.history_search.is_open()
            && self.profile_card.is_none()
            && !self.chat.pinned_messages_open
        {
            self.draw_admission_request(interface.ctx());
        }
        if !self.settings_dialog
            && !self.room_dialog
            && !self.message_changes.has_dialog()
            && !self.invite_dialog
            && !self.share_dialog
            && self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.file_drop.pending.is_none()
            && !self.chat.attachments.is_open()
            && !self.chat.history_search.is_open()
            && self.profile_card.is_none()
        {
            self.show_pinned_messages(interface.ctx());
        }
        if !self.settings_dialog
            && self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.file_drop.pending.is_none()
            && let Some(room_id) = &self.room.id
            && let Some(message_key) = self.chat.attachments.show(
                interface.ctx(),
                &self.chat.messages,
                &mut self.chat.media_picker,
                &self.paths.files,
                &self.room.own_id,
                self.chat
                    .timeline
                    .index
                    .is_some()
                    .then_some((&self.history_storage, room_id.as_str())),
            )
        {
            self.actions.push(Action::JumpToMessage {
                room_id: room_id.clone(),
                message_key,
            });
        }
        if self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && let Some((room_id, message_key)) =
                self.all_history
                    .show(interface.ctx(), &self.paths.chats, self.room.id.as_deref())
        {
            self.actions.push(Action::JumpToMessage {
                room_id,
                message_key,
            });
        }
        if let Some((room_id, message_key)) = self.chat.history_search.show(
            interface.ctx(),
            self.room
                .id
                .as_deref()
                .map(|room_id| (room_id, self.room.name.as_str())),
            &self.chat.messages,
            self.chat
                .timeline
                .index
                .is_some()
                .then_some(self.paths.chats.as_path()),
        ) {
            self.actions.push(Action::JumpToMessage {
                room_id,
                message_key,
            });
        }
        self.chat
            .attachments
            .show_image_viewer(interface.ctx(), &self.paths.files);
        self.chat
            .video_previews
            .draw_player(interface.ctx(), frame, &self.paths.root);
        if let Some(pending) = self.file_drop.show(interface.ctx(), chat_accepts_files) {
            if self.room.id.as_ref() == Some(&pending.room_id)
                && self.chat.channel == pending.channel
                && let Some(handle) = &self.room.handle
            {
                let (queued, unsent) = pending.enqueue(&handle.commands);
                self.status = if unsent.is_some() {
                    tr!(the_send_queue_is_unavailable_your_files_and_caption).into()
                } else {
                    format!("Подготовка сообщения: файлов {queued}…")
                };
                self.file_drop.pending = unsent;
            } else {
                self.status = tr!(the_room_changed_files_were_not_sent).into();
            }
        }
        if self.missed_calls_dialog
            && self.call.incoming_call.is_none()
            && self.friend_request.is_none()
            && self.settings.missed_calls.show(interface.ctx())
        {
            self.missed_calls_dialog = false;
        }
        self.apply_actions(interface.ctx());
        self.draw_stream_window(interface.ctx());
        self.draw_game_overlay(interface.ctx());
    }
    fn on_exit(&mut self, graphics_context: Option<&eframe::glow::Context>) {
        self.chat.video_previews.close_player();
        self.history_retention.stop();
        self.window_preferences.flush();
        self.leave_room();
        let _ = self.contacts.stop_and_wait();
        self.encoder_workers.release_idle();
        self.decoder_workers.release_idle();
        if let Some(graphics_context) = graphics_context {
            for (_, mut renderer) in self.renderers.drain() {
                renderer.destroy(graphics_context);
            }
        }
        self.save_settings();
    }
}
