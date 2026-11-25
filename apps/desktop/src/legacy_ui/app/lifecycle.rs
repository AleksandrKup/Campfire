use super::Campfire;
use super::update::Message;
use crate::localization::tr;
use campfire_application::playback::DecoderFactory;
use eframe::egui;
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
        self.poll_network_resume();
        self.poll_global_shortcuts(context);
        self.poll_avatar_selection();
        self.poll_device_queries();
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
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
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
            self.window_preferences
                .observe(_frame, self.call_presentation.is_fullscreen());
            #[cfg(target_os = "linux")]
            self.window_preferences
                .observe(context, self.call_presentation.is_fullscreen());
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
        self.poll_portable_update();
        self.poll_message_changes();
        self.poll_friend_requests();
        self.refresh_overlay_monitors(_frame);
        self.update_game_overlay(context);
        context.request_repaint_after(Duration::from_millis(
            if !self.playback.is_empty() || self.sharing.is_some() || self.pending_share.is_some() {
                8
            } else if self.call.in_voice || self.microphone_check.is_some() {
                10
            } else {
                100
            },
        ));
    }
    fn ui(&mut self, interface: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let main_visible = interface.input(|input| {
            input.viewport().visible() != Some(false) && input.viewport().minimized != Some(true)
        });
        if main_visible {
            if let Some(pending) = self.view(interface) {
                self.update(Message::ConfirmFiles(pending), interface.ctx());
            }
            self.apply_actions(interface.ctx());
        }
        // Eframe still services a hidden parent while a child is visible.
        self.draw_stream_window(interface.ctx());
        self.draw_game_overlay(interface.ctx());
    }

    fn on_exit(&mut self, graphics_context: Option<&eframe::glow::Context>) {
        self.history_retention.stop();
        self.window_preferences.flush();
        self.leave_room();
        let _ = self.contacts.stop_and_wait();
        self.encoder_workers.release_idle();
        self.decoder_workers.release_idle();
        self.video_presentation.shutdown(graphics_context);
        self.save_settings();
    }
}
