use super::{Action, Campfire};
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
            self.status = "Не удалось сохранить настройки".into();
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
        settings_ui::section(interface, "Имя в Campfire", |interface| {
            interface.add(
                egui::TextEdit::singleline(&mut self.settings.name)
                    .char_limit(40)
                    .desired_width(interface.available_width())
                    .hint_text("Введите имя"),
            );
            if self.room.handle.is_some() {
                interface.label(
                    RichText::new("Имя применяется на ходу. В комнате с отдельным ником используется этот ник.")
                        .color(muted_text_color())
                        .size(13.0),
                );
            }
            if interface.button("Взять ник из Steam").clicked() {
                self.actions.push(Action::SteamName);
            }
        });
        settings_ui::section(interface, "Статус", |interface| {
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
                        .hint_text("Свой текст статуса"),
                )
                .changed();
            if previous != self.settings.profile_presence.mode || text_changed {
                self.settings_changed_at = Some(Instant::now());
            }
            interface.label("«Не беспокоить» отключает мелодию входящего звонка. «Невидимый» показывает друзьям «Не в сети» и скрывает текст статуса; присутствие в общей комнате остаётся видимым.");
        });
        self.draw_game_activity_settings(interface);
        if let Some(room_id) = self.room.id.clone() {
            settings_ui::section(
                interface,
                "Ник в текущей комнате",
                |interface| {
                    interface.label(&self.room.name);
                    interface.label("Пустое поле использует общее имя. Другие комнаты и список друзей не меняются.");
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
                        && interface.button("Использовать общее имя").clicked()
                    {
                        self.settings.room_nicknames.remove(&room_id);
                        self.settings_changed_at = Some(Instant::now());
                    }
                },
            );
        }
        self.draw_key_protection(interface);
        self.draw_profile_backup(interface);
        self.draw_profile_import(interface);
    }

    fn draw_application_settings(&mut self, interface: &mut egui::Ui) {
        self.draw_game_overlay_settings(interface);
        if self.settings.appearance.show(interface) {
            crate::ui::theme::apply_preferences(interface.ctx(), self.settings.appearance);
            self.settings_changed_at = Some(Instant::now());
        }
        settings_ui::section(interface, "Интерфейс", |interface| {
            let scale = settings_ui::row(
                interface,
                "Масштаб",
                "100% соответствует масштабу Windows.",
                |interface, width| self.settings.interface_scale.picker(interface, width),
            );
            self.set_interface_scale(interface.ctx(), scale);
        });
        self.draw_network_settings(interface);
        settings_ui::section(
            interface,
            "О сборке",
            |interface| match crate::build_info::draw(interface, &self.paths.settings) {
                Ok(Some(path)) => {
                    self.status = "Сведения о сборке сохранены".into();
                    self.diagnostic_report = Some(path);
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = format!("Не удалось сохранить сведения о сборке: {error:#}")
                }
            },
        );
        settings_ui::section(interface, "Диагностика", |interface| {
            interface.label("Версия приложения, настройки медиа и счётчики текущего сеанса.");
            self.draw_live_quality(interface);
            if interface.button("Сохранить отчёт").clicked() {
                self.actions.push(Action::ExportDiagnostics);
            }
            if let Some(path) = &self.diagnostic_report
                && interface.button("Показать отчёт в папке").clicked()
            {
                self.actions.push(Action::Reveal(path.clone()));
            }
        });
        if interface
            .checkbox(
                &mut self.settings.approve_room_invites_automatically,
                "Пускать в комнаты по действующему приглашению автоматически",
            )
            .changed()
        {
            self.save_settings();
        }
        self.draw_portable_updates(interface);
        self.draw_history_retention_settings(interface);
        settings_ui::section(
            interface,
            "Лицензии библиотек и шрифтов",
            |interface| match self.notice_browser.draw(interface, &self.paths.settings) {
                Ok(Some(path)) => {
                    self.diagnostic_report = Some(path);
                    self.status = "Каталог лицензий сохранён".into();
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = format!("Не удалось обновить сведения о лицензиях: {error:#}")
                }
            },
        );
        settings_ui::section(interface, "Анимации", |interface| {
            if settings_ui::row(
                interface,
                "Отключить анимации",
                "Мгновенные переходы и прокрутка.",
                |interface, _| {
                    settings_ui::toggle(
                        interface,
                        "Отключить анимации",
                        &mut self.settings.reduced_motion,
                    )
                },
            ) {
                crate::ui::motion::apply(interface.ctx(), self.settings.reduced_motion);
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, "Отображение чата", |interface| {
            if settings_ui::row(
                interface,
                "Плотность сообщений",
                "Компактный режим скрывает аватары и уменьшает отступы.",
                |interface, width| {
                    let previous = self.settings.chat_density;
                    egui::ComboBox::from_id_salt("chat_density")
                        .width(width)
                        .selected_text(match previous {
                            crate::ui::chat::layout::ChatDensity::Comfortable => "Обычная",
                            crate::ui::chat::layout::ChatDensity::Compact => "Компактная",
                        })
                        .show_ui(interface, |interface| {
                            for (density, label) in [
                                (crate::ui::chat::layout::ChatDensity::Comfortable, "Обычная"),
                                (crate::ui::chat::layout::ChatDensity::Compact, "Компактная"),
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
        settings_ui::section(interface, "Запуск и закрытие", |interface| {
            let mut startup = crate::desktop_integration::startup_enabled();
            let startup_changed = settings_ui::row(
                interface,
                "Автозапуск",
                "Открывать Campfire при входе в Windows.",
                |interface, _| settings_ui::toggle(interface, "Автозапуск Campfire", &mut startup),
            );
            if startup_changed && let Err(error) = crate::desktop_integration::set_startup(startup)
            {
                self.status = format!("Не удалось изменить автозапуск: {error:#}");
            }
            interface.separator();
            if settings_ui::row(
                interface,
                "Сворачивать в трей",
                "Закрытие окна сохраняет активный звонок.",
                |interface, _| {
                    interface
                        .add_enabled_ui(self.desktop.is_some(), |interface| {
                            settings_ui::toggle(
                                interface,
                                "Сворачивать в трей",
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
                .button("Повторить регистрацию глобальных клавиш")
                .clicked()
        {
            registration.retry();
        }
        settings_ui::section(interface, "Завершение работы", |interface| {
            if interface
                .button(RichText::new("Выйти из Campfire").color(danger_color()))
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
        settings_ui::section(interface, "Уведомления Windows", |interface| {
            let previous = self.settings.desktop_notifications;
            let preferences = &mut self.settings.desktop_notifications;
            interface.checkbox(&mut preferences.enabled, "Показывать уведомления Windows");
            interface.add_enabled_ui(preferences.enabled, |interface| {
                interface.checkbox(&mut preferences.messages, "Новые сообщения");
                interface.add_enabled_ui(preferences.messages, |interface| {
                    interface.checkbox(&mut preferences.mentions_only, "Только упоминания меня");
                });
                interface.checkbox(&mut preferences.calls, "Входящие звонки");
                interface.checkbox(&mut preferences.show_content, "Показывать имена и текст");
            });
            interface.small("Только когда Campfire не в фокусе. «Не беспокоить» отключает показ. Без показа содержимого Windows получает только общий текст события.");
            interface.small("Уведомление значка трея; Windows может скрыть его своими настройками. Щелчок открывает Campfire, но не принимает звонок.");
            if previous != *preferences {
                self.settings_changed_at = Some(Instant::now());
                if let Some(desktop) = &self.desktop {
                    desktop.dismiss_notification();
                }
            }
        });
        settings_ui::section(
            interface,
            "Звуковые уведомления",
            |interface| {
                let previous = self.settings.notification_sounds;
                let preferences = &mut self.settings.notification_sounds;
                settings_ui::row(
                    interface,
                    "Входящий вызов",
                    "",
                    |interface, _| {
                        settings_ui::toggle(
                            interface,
                            "Звук входящего вызова",
                            &mut preferences.ringtone,
                        );
                    },
                );
                interface.separator();
                settings_ui::row(
                    interface,
                    "Вход и выход участников",
                    "",
                    |interface, _| {
                        settings_ui::toggle(
                            interface,
                            "Звук входа и выхода участников",
                            &mut preferences.participant_activity,
                        );
                    },
                );
                interface.separator();
                settings_ui::row(interface, "Громкость", "", |interface, width| {
                    interface.spacing_mut().slider_width = (width - 52.0).max(45.0);
                    interface.add(
                        egui::Slider::new(&mut preferences.volume_percent, 0..=100).suffix("%"),
                    );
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
                if interface.button("Прослушать пример").clicked() {
                    if let Err(error) = self.ensure_audio_output() {
                        self.status = error.to_string();
                    } else if let Some(audio) = &self.call.audio {
                        audio.participant_sound(
                            crate::notification_sounds::ActivitySound::Joined,
                            self.settings.notification_sounds.volume_percent,
                        );
                    }
                }
            },
        );
    }
}
