use super::Campfire;
use crate::media::audio::{CaptureEffects, MAX_MICROPHONE_GAIN_PERCENT, NoiseSuppression};
use crate::ui::settings as settings_ui;
use crate::ui::theme::danger_color;
use eframe::egui;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const NOISE_SUPPRESSION_OPTIONS: [(NoiseSuppression, &str); 4] = [
    (NoiseSuppression::Off, "Выключено"),
    (NoiseSuppression::Low, "Слабое"),
    (NoiseSuppression::Moderate, "Среднее"),
    (NoiseSuppression::High, "Сильное"),
];

impl Campfire {
    pub(super) fn capture_effects(&self) -> CaptureEffects {
        CaptureEffects {
            noise_suppression: self.settings.noise_suppression,
            automatic_gain: self.settings.automatic_gain,
        }
    }

    fn draw_microphone_gain(&mut self, interface: &mut egui::Ui) {
        if settings_ui::row(interface, "Усиление", "", |interface, width| {
            interface.spacing_mut().slider_width = (width - 52.0).max(45.0);
            interface
                .add(
                    egui::Slider::new(
                        &mut self.settings.microphone_gain_percent,
                        0..=MAX_MICROPHONE_GAIN_PERCENT,
                    )
                    .suffix("%"),
                )
                .changed()
        }) {
            self.settings_changed_at = Some(Instant::now());
            if let Some(check) = &self.microphone_check {
                check.set_gain(self.settings.microphone_gain_percent);
            }
        }
        if self.call.in_voice
            && let Some(audio) = &self.call.audio
        {
            let level = f32::from_bits(audio.level.load(Ordering::Relaxed)).clamp(0.0, 1.0);
            interface.add(egui::ProgressBar::new(level).text("Уровень микрофона"));
        }
        if self
            .last_microphone_clip
            .is_some_and(|time| time.elapsed() < Duration::from_millis(700))
        {
            interface.colored_label(danger_color(), "Перегрузка микрофона — уменьшите усиление");
        }
    }

    fn draw_microphone_check(&mut self, interface: &mut egui::Ui) {
        if let Some(check) = &self.microphone_check {
            check.set_voice_activation(self.effective_voice_activation());
        }
        let running = self.microphone_check.is_some();
        let hint = if self.call.in_voice {
            "Сначала выйдите из голосового канала."
        } else {
            "В наушниках вы услышите себя. Проверка длится до 30 секунд."
        };
        let clicked = settings_ui::row(
            interface,
            "Локальное прослушивание",
            hint,
            |interface, _| {
                interface
                    .add_enabled(
                        !self.call.in_voice,
                        egui::Button::new(if running {
                            "Остановить"
                        } else {
                            "Проверить"
                        })
                        .min_size(egui::vec2(108.0, 32.0)),
                    )
                    .clicked()
            },
        );
        if clicked {
            if running {
                self.microphone_check.take();
            } else {
                self.microphone_check =
                    Some(crate::media::microphone_check::MicrophoneCheck::start(
                        &self.settings.input_device,
                        &self.settings.output_device,
                        self.settings.microphone_gain_percent,
                        self.effective_voice_activation(),
                        self.capture_effects(),
                    ));
            }
        }
        if let Some(check) = &self.microphone_check {
            let text = if check.ready() {
                "Уровень микрофона"
            } else {
                "Подключаем устройство…"
            };
            interface.add(egui::ProgressBar::new(check.level()).text(text));
        }
    }

    pub(super) fn draw_voice_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(
            interface,
            "Обработка микрофона",
            |interface| {
                let echo_changed = settings_ui::row(
                    interface,
                    "Подавление эха",
                    "Уменьшает попадание звука Campfire из колонок в микрофон.",
                    |interface, _| {
                        settings_ui::toggle(
                            interface,
                            "Подавление эха",
                            &mut self.settings.echo_cancellation,
                        )
                    },
                );
                interface.separator();
                let noise_changed = settings_ui::row(
                    interface,
                    "Шумоподавление",
                    "Уменьшает фоновый шум. Результат можно услышать при проверке микрофона.",
                    |interface, width| {
                        noise_suppression_picker(
                            interface,
                            width,
                            &mut self.settings.noise_suppression,
                        )
                    },
                );
                interface.separator();
                let gain_changed = settings_ui::row(
                    interface,
                    "Автоматическое усиление",
                    "Повышает уровень тихой речи и ограничивает громкие пики.",
                    |interface, _| {
                        settings_ui::toggle(
                            interface,
                            "Автоматическое усиление",
                            &mut self.settings.automatic_gain,
                        )
                    },
                );
                if echo_changed || noise_changed || gain_changed {
                    self.settings_changed_at = Some(Instant::now());
                    if let Some(check) = &self.microphone_check {
                        check.set_capture_effects(self.capture_effects());
                    }
                }
            },
        );
        settings_ui::section(interface, "Активация голоса", |interface| {
            if crate::ui::voice_activation::controls(
                interface,
                &mut self.settings.voice_activation,
                self.settings.push_to_talk,
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, "Устройства", |interface| {
            if settings_ui::row(interface, "Микрофон", "", |interface, width| {
                device_picker(
                    interface,
                    "input",
                    width,
                    &mut self.settings.input_device,
                    &self.input_devices,
                )
            }) {
                self.settings_changed_at = Some(Instant::now());
            }
            interface.separator();
            if settings_ui::row(
                interface,
                "Наушники или колонки",
                "",
                |interface, width| {
                    device_picker(
                        interface,
                        "output",
                        width,
                        &mut self.settings.output_device,
                        &self.output_devices,
                    )
                },
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
            interface.separator();
            self.draw_microphone_gain(interface);
            interface.small("Выбор применяется к текущему звонку и звуку трансляций.");
            if interface.button("Обновить список устройств").clicked() {
                (self.input_devices, self.output_devices) = crate::media::audio::devices();
            }
        });
        settings_ui::section(
            interface,
            "Режим передачи голоса",
            |interface| {
                let previous_shortcut = self.settings.talk_shortcut;
                let previous_mode = self.settings.push_to_talk;
                interface.horizontal_wrapped(|interface| {
                    interface.selectable_value(
                        &mut self.settings.push_to_talk,
                        false,
                        "Открытый микрофон",
                    );
                    interface.selectable_value(&mut self.settings.push_to_talk, true, "По клавише");
                });
                if self.settings.push_to_talk {
                    interface.separator();
                    settings_ui::row(
                        interface,
                        "Клавиша",
                        if cfg!(windows) {
                            "Сочетание работает и при фокусе на игре."
                        } else {
                            "Сочетание работает в активном окне Campfire."
                        },
                        |interface, width| {
                            egui::ComboBox::from_id_salt("talk_key")
                                .width(width)
                                .selected_text(self.settings.talk_shortcut.label())
                                .show_ui(interface, |interface| {
                                    for (key, label) in crate::talk_shortcut::available_keys() {
                                        interface.selectable_value(
                                            &mut self.settings.talk_shortcut.virtual_key,
                                            key,
                                            label,
                                        );
                                    }
                                });
                        },
                    );
                    settings_ui::row(interface, "Модификаторы", "", |interface, _| {
                        interface.horizontal_wrapped(|interface| {
                            interface.checkbox(&mut self.settings.talk_shortcut.control, "Ctrl");
                            interface.checkbox(&mut self.settings.talk_shortcut.alt, "Alt");
                            interface.checkbox(&mut self.settings.talk_shortcut.shift, "Shift");
                        });
                    });
                    settings_ui::row(
                        interface,
                        "Задержка отпускания",
                        "",
                        |interface, width| {
                            interface.spacing_mut().slider_width = (width - 58.0).max(45.0);
                            interface.add(
                                egui::Slider::new(
                                    &mut self.settings.talk_shortcut.release_delay_milliseconds,
                                    0..=500,
                                )
                                .suffix(" мс"),
                            );
                        },
                    );
                }
                self.settings.talk_shortcut.normalize();
                if previous_shortcut != self.settings.talk_shortcut
                    || previous_mode != self.settings.push_to_talk
                {
                    self.settings_changed_at = Some(Instant::now());
                }
            },
        );
        settings_ui::section(
            interface,
            "Проверка микрофона",
            |interface| {
                self.draw_microphone_check(interface);
            },
        );
    }
}

fn noise_suppression_picker(
    interface: &mut egui::Ui,
    width: f32,
    selected: &mut NoiseSuppression,
) -> bool {
    let previous = *selected;
    let selected_label = NOISE_SUPPRESSION_OPTIONS
        .iter()
        .find(|(level, _)| *level == previous)
        .map_or("", |(_, label)| *label);
    egui::ComboBox::from_id_salt("microphone_noise_suppression")
        .width(width)
        .selected_text(selected_label)
        .show_ui(interface, |interface| {
            for (level, label) in NOISE_SUPPRESSION_OPTIONS {
                interface.selectable_value(selected, level, label);
            }
        });
    *selected != previous
}

fn device_picker(
    interface: &mut egui::Ui,
    id: &str,
    width: f32,
    selected: &mut String,
    devices: &crate::media::audio::DeviceList,
) -> bool {
    let previous = selected.clone();
    let name = devices
        .iter()
        .find(|(id, _)| id == selected)
        .map(|(_, name)| name.as_str())
        .unwrap_or("По умолчанию");
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .truncate()
        .selected_text(name)
        .show_ui(interface, |interface| {
            interface.selectable_value(selected, String::new(), "По умолчанию");
            for (id, name) in devices {
                interface.selectable_value(selected, id.clone(), name);
            }
        });
    *selected != previous
}
