use super::{Action, Campfire};
use crate::localization::tr;
use crate::ui::interface_scale::InterfaceScale;
use crate::ui::settings::{self as settings_ui, SettingsPage};
use crate::ui::theme::{danger_color, muted_text_color};
use eframe::egui::{self, RichText};
use std::time::Instant;

impl Campfire {
    pub(super) fn set_interface_scale(&mut self, context: &egui::Context, scale: InterfaceScale) {
        if self.settings.interface_scale != scale {
            self.settings.interface_scale = scale;
            scale.apply(context);
            self.settings_changed_at = Some(Instant::now());
        }
    }

    pub(super) fn save_settings(&mut self) {
        self.context
            .send_viewport_cmd(egui::ViewportCommand::Title(format!(
                "{} — Campfire",
                self.settings.name
            )));
        self.contact_profile_dirty = true;
        if let Err(error) =
            crate::storage::save_json(&self.paths.settings.join("settings.json"), &self.settings)
        {
            eprintln!("settings: {error:#}");
            self.status = tr!(could_not_save_settings).into();
        }
    }

    pub(super) fn draw_settings(&mut self, context: &egui::Context) {
        let (page, close) =
            settings_ui::show(context, self.settings_page, |interface, page| match page {
                SettingsPage::Profile => self.draw_profile_settings(interface),
                SettingsPage::Application => self.draw_application_settings(interface),
                SettingsPage::Voice => self.draw_voice_settings(interface),
                SettingsPage::Notifications => self.draw_notification_settings(interface),
                SettingsPage::Storage => self.draw_storage_settings(interface),
            });
        self.settings_page = page;
        if close || page != SettingsPage::Storage {
            self.storage_state.dismiss_confirmation();
        }
        if close {
            self.history_retention.dismiss_confirmation();
            self.settings_dialog = false;
            self.settings_changed_at = None;
            self.save_settings();
        }
        if close || page != SettingsPage::Voice {
            self.microphone_check.take();
        }
        if close || page != SettingsPage::Profile {
            self.profile_backup.form.clear();
            self.profile_import.clear();
        }
    }

    fn draw_profile_settings(&mut self, interface: &mut egui::Ui) {
        self.draw_avatar_settings(interface);
        settings_ui::section(interface, tr!(campfire_name), |interface| {
            interface.add(
                egui::TextEdit::singleline(&mut self.settings.name)
                    .char_limit(40)
                    .desired_width(interface.available_width())
                    .hint_text(tr!(enter_your_name)),
            );
            if self.room.handle.is_some() {
                interface.label(
                    RichText::new(tr!(
                        changes_take_effect_immediately_rooms_with_a_custom_nickname
                    ))
                    .color(muted_text_color())
                    .size(13.0),
                );
            }
            if interface.button(tr!(use_steam_nickname)).clicked() {
                self.actions.push(Action::SteamName);
            }
        });
        settings_ui::section(interface, tr!(status), |interface| {
            let previous = self.settings.profile_presence.mode;
            egui::ComboBox::from_id_salt("profile_presence_mode")
                .selected_text(previous.label())
                .show_ui(interface, |interface| {
                    for mode in crate::profile_presence::PresenceMode::ALL {
                        interface.selectable_value(
                            &mut self.settings.profile_presence.mode,
                            mode,
                            mode.label(),
                        );
                    }
                });
            let text_changed = interface
                .add(
                    egui::TextEdit::singleline(&mut self.settings.profile_presence.status)
                        .char_limit(128)
                        .desired_width(interface.available_width())
                        .hint_text(tr!(custom_status)),
                )
                .changed();
            if previous != self.settings.profile_presence.mode || text_changed {
                self.settings_changed_at = Some(Instant::now());
            }
            interface.label(tr!(
                do_not_disturb_silences_incoming_calls_invisible_shows_you
            ));
        });
        self.draw_game_activity_settings(interface);
        if let Some(room_id) = self.room.id.clone() {
            settings_ui::section(interface, tr!(nickname_in_this_room), |interface| {
                interface.label(&self.room.name);
                interface.label(tr!(leave_blank_to_use_your_campfire_name_this_nickname));
                let mut nickname = self
                    .settings
                    .room_nicknames
                    .get(&room_id)
                    .cloned()
                    .unwrap_or_default();
                if interface
                    .add(
                        egui::TextEdit::singleline(&mut nickname)
                            .char_limit(40)
                            .hint_text(&self.settings.name)
                            .desired_width(interface.available_width()),
                    )
                    .changed()
                {
                    if !nickname.is_empty() {
                        self.settings
                            .room_nicknames
                            .insert(room_id.clone(), nickname);
                    } else {
                        self.settings.room_nicknames.remove(&room_id);
                    }
                    self.settings_changed_at = Some(Instant::now());
                }
                if self.settings.room_nicknames.contains_key(&room_id)
                    && interface.button(tr!(use_campfire_name)).clicked()
                {
                    self.settings.room_nicknames.remove(&room_id);
                    self.settings_changed_at = Some(Instant::now());
                }
            });
        }
        self.draw_key_protection(interface);
        self.draw_profile_backup(interface);
        self.draw_profile_import(interface);
    }

    fn draw_application_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, tr!(interface), |interface| {
            settings_ui::row(
                interface,
                tr!(interface_language),
                "",
                |interface, width| {
                    let selected = crate::localization::selected_language();
                    egui::ComboBox::from_id_salt("interface_language")
                        .width(width)
                        .selected_text(selected.name)
                        .show_ui(interface, |interface| {
                            for language in crate::localization::LANGUAGES {
                                if interface
                                    .selectable_label(language.code == selected.code, language.name)
                                    .clicked()
                                    && language.code != selected.code
                                {
                                    self.settings.interface_language = language.code.to_owned();
                                    crate::localization::select(language.code);
                                    self.settings_changed_at = Some(Instant::now());
                                    interface.ctx().request_repaint();
                                }
                            }
                        });
                },
            );
            let scale = settings_ui::row(
                interface,
                tr!(scale),
                tr!(message_100_follows_the_system_display_scale),
                |interface, width| self.settings.interface_scale.picker(interface, width),
            );
            self.set_interface_scale(interface.ctx(), scale);
        });
        self.draw_game_overlay_settings(interface);
        if self.settings.appearance.show(interface) {
            crate::ui::theme::apply_preferences(interface.ctx(), self.settings.appearance);
            self.settings_changed_at = Some(Instant::now());
        }
        self.draw_network_settings(interface);
        settings_ui::section(interface, tr!(build_information), |interface| {
            match crate::build_info::draw(interface, &self.paths.settings) {
                Ok(Some(path)) => {
                    self.status = tr!(build_information_saved).into();
                    self.diagnostic_report = Some(path);
                }
                Ok(None) => {}
                Err(error) => self.status = tr!(could_not_save_build_information, error = error),
            }
        });
        settings_ui::section(interface, tr!(diagnostics), |interface| {
            interface.label(tr!(app_version_media_settings_and_current_session_counters));
            self.draw_live_quality(interface);
            if interface.button(tr!(save_report)).clicked() {
                self.actions.push(Action::ExportDiagnostics);
            }
            if let Some(path) = &self.diagnostic_report
                && interface.button(tr!(show_report_in_folder)).clicked()
            {
                self.actions.push(Action::Reveal(path.clone()));
            }
        });
        self.draw_portable_updates(interface);
        self.draw_history_retention_settings(interface);
        settings_ui::section(
            interface,
            tr!(library_and_font_licenses),
            |interface| match self.notice_browser.draw(interface, &self.paths.settings) {
                Ok(Some(path)) => {
                    self.diagnostic_report = Some(path);
                    self.status = tr!(license_catalog_saved).into();
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = tr!(could_not_update_license_information, error = error)
                }
            },
        );
        settings_ui::section(interface, tr!(animations), |interface| {
            if settings_ui::row(
                interface,
                tr!(disable_animations),
                tr!(make_transitions_and_scrolling_instant),
                |interface, _| {
                    settings_ui::toggle(
                        interface,
                        tr!(disable_animations),
                        &mut self.settings.reduced_motion,
                    )
                },
            ) {
                crate::ui::motion::apply(interface.ctx(), self.settings.reduced_motion);
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, tr!(chat_appearance), |interface| {
            if settings_ui::row(
                interface,
                tr!(message_density),
                tr!(compact_mode_hides_avatars_and_reduces_spacing),
                |interface, width| {
                    let previous = self.settings.chat_density;
                    egui::ComboBox::from_id_salt("chat_density")
                        .width(width)
                        .selected_text(match previous {
                            crate::ui::chat::layout::ChatDensity::Comfortable => tr!(comfortable),
                            crate::ui::chat::layout::ChatDensity::Compact => tr!(compact),
                        })
                        .show_ui(interface, |interface| {
                            for (density, label) in [
                                (
                                    crate::ui::chat::layout::ChatDensity::Comfortable,
                                    tr!(comfortable),
                                ),
                                (crate::ui::chat::layout::ChatDensity::Compact, tr!(compact)),
                            ] {
                                interface.selectable_value(
                                    &mut self.settings.chat_density,
                                    density,
                                    label,
                                );
                            }
                        });
                    previous != self.settings.chat_density
                },
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, tr!(startup_and_closing), |interface| {
            let mut startup = crate::desktop_integration::startup_enabled();
            let startup_changed = settings_ui::row(
                interface,
                tr!(start_at_login),
                tr!(open_campfire_when_you_sign_in),
                |interface, _| {
                    settings_ui::toggle(interface, tr!(start_campfire_at_login), &mut startup)
                },
            );
            if startup_changed && let Err(error) = crate::desktop_integration::set_startup(startup)
            {
                self.status = tr!(could_not_change_startup_settings, error = error);
            }
            interface.separator();
            if settings_ui::row(
                interface,
                tr!(minimize_to_tray),
                tr!(closing_the_window_keeps_your_call_connected),
                |interface, _| {
                    interface
                        .add_enabled_ui(self.desktop.is_some(), |interface| {
                            settings_ui::toggle(
                                interface,
                                tr!(minimize_to_tray),
                                &mut self.settings.close_to_tray,
                            )
                        })
                        .inner
                },
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
        });
        crate::application_shortcuts::show(interface, self.active_talk_shortcut());
        let errors = match &self.global_shortcuts {
            Ok(registration) => registration.errors.clone(),
            Err(error) => vec![error.clone()],
        };
        if crate::global_shortcuts::show(interface, &mut self.settings.global_shortcuts, &errors) {
            self.settings_changed_at = Some(Instant::now());
        }
        if let Ok(registration) = &mut self.global_shortcuts
            && interface
                .button(tr!(register_global_shortcuts_again))
                .clicked()
        {
            registration.retry();
        }
        settings_ui::section(interface, tr!(exit), |interface| {
            if interface
                .button(RichText::new(tr!(quit_campfire)).color(danger_color()))
                .clicked()
            {
                self.exiting = true;
                interface
                    .ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }

    fn draw_notification_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, tr!(desktop_notification_settings), |interface| {
            let previous = self.settings.desktop_notifications;
            let preferences = &mut self.settings.desktop_notifications;
            interface.checkbox(
                &mut preferences.enabled,
                tr!(show_message_and_call_notifications),
            );
            interface.add_enabled_ui(preferences.enabled, |interface| {
                interface.checkbox(&mut preferences.messages, tr!(new_messages));
                interface.add_enabled_ui(preferences.messages, |interface| {
                    interface.checkbox(&mut preferences.mentions_only, tr!(only_mentions_of_me));
                });
                interface.checkbox(&mut preferences.calls, tr!(incoming_calls));
                interface.checkbox(
                    &mut preferences.show_content,
                    tr!(show_notification_previews),
                );
            });
            interface.small(tr!(message_and_call_notification_help));
            #[cfg(windows)]
            interface.small(tr!(
                windows_can_hide_tray_notifications_in_its_settings_clicking
            ));
            interface.separator();
            interface.checkbox(
                &mut preferences.friends_online,
                tr!(notify_when_friends_come_online),
            );
            if previous != *preferences {
                self.settings_changed_at = Some(Instant::now());
                if let Some(desktop) = &self.desktop {
                    desktop.dismiss_notification();
                }
            }
        });
        settings_ui::section(interface, tr!(notification_sounds), |interface| {
            let previous = self.settings.notification_sounds;
            let preferences = &mut self.settings.notification_sounds;
            settings_ui::row(interface, tr!(incoming_call), "", |interface, _| {
                settings_ui::toggle(
                    interface,
                    tr!(incoming_call_sound),
                    &mut preferences.ringtone,
                );
            });
            interface.separator();
            settings_ui::row(
                interface,
                tr!(members_joining_and_leaving),
                "",
                |interface, _| {
                    settings_ui::toggle(
                        interface,
                        tr!(join_and_leave_sounds),
                        &mut preferences.participant_activity,
                    );
                },
            );
            interface.separator();
            settings_ui::row(interface, tr!(volume), "", |interface, width| {
                interface.spacing_mut().slider_width = (width - 52.0).max(45.0);
                interface
                    .add(egui::Slider::new(&mut preferences.volume_percent, 0..=100).suffix("%"));
            });
            if previous != *preferences {
                self.settings_changed_at = Some(Instant::now());
                if let Some(audio) = &self.call.audio {
                    audio.notification_volume(preferences.volume_percent);
                    if !preferences.ringtone {
                        audio.remove_peer("__ring");
                    }
                    if !preferences.participant_activity {
                        audio.remove_peer("__activity");
                    }
                }
            }
            if interface.button(tr!(play_preview)).clicked() {
                if let Err(error) = self.ensure_audio_output() {
                    self.status = error.to_string();
                } else if let Some(audio) = &self.call.audio {
                    audio.participant_sound(
                        crate::notification_sounds::ActivitySound::Joined,
                        self.settings.notification_sounds.volume_percent,
                    );
                }
            }
        });
    }
}
