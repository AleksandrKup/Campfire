use super::{Action, Campfire};
use crate::localization::tr;
use crate::media::audio::{
    CaptureEffects, InputProcessing, MAX_MICROPHONE_GAIN_PERCENT, NoiseSuppression,
};
use crate::ui::settings as settings_ui;
use crate::ui::theme::danger_color;
use campfire_application::devices::AudioDevice;
use eframe::egui;
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn voice_processing(&self) -> InputProcessing {
        InputProcessing {
            gain_percent: self.settings.microphone_gain_percent,
            echo_cancellation: self.settings.echo_cancellation,
            effects: self.capture_effects(),
            activation: self.effective_voice_activation(),
        }
    }

    pub(super) fn capture_effects(&self) -> CaptureEffects {
        CaptureEffects {
            noise_suppression: self.settings.noise_suppression,
            automatic_gain: self.settings.automatic_gain,
        }
    }

    fn draw_microphone_gain(&mut self, interface: &mut egui::Ui) {
        if settings_ui::row(interface, tr!(gain), "", |interface, width| {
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
            let level = audio.input_level().clamp(0.0, 1.0);
            interface.add(egui::ProgressBar::new(level).text(tr!(microphone_level)));
        }
        if self
            .last_microphone_clip
            .is_some_and(|time| time.elapsed() < Duration::from_millis(700))
        {
            interface.colored_label(
                danger_color(),
                tr!(the_limiter_is_reducing_microphone_peaks),
            );
        }
    }

    fn draw_microphone_check(&mut self, interface: &mut egui::Ui) {
        if let Some(check) = &self.microphone_check {
            check.set_voice_activation(self.effective_voice_activation());
        }
        let running = self.microphone_check.is_some();
        let hint = if self.call.in_voice {
            tr!(leave_the_voice_channel_first)
        } else {
            tr!(you_will_hear_yourself_through_your_headphones_the_test)
        };
        let clicked = settings_ui::row(interface, tr!(local_monitoring), hint, |interface, _| {
            interface
                .add_enabled(
                    !self.call.in_voice,
                    egui::Button::new(if running { tr!(stop) } else { tr!(test) })
                        .min_size(egui::vec2(108.0, 32.0)),
                )
                .clicked()
        });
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
                tr!(microphone_level)
            } else {
                tr!(connecting_device)
            };
            interface.add(egui::ProgressBar::new(check.level()).text(text));
        }
    }

    pub(super) fn draw_voice_settings(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, tr!(microphone_processing), |interface| {
            let echo_changed = settings_ui::row(
                interface,
                tr!(echo_cancellation),
                tr!(reduces_campfire_playback_picked_up_by_your_microphone),
                |interface, _| {
                    settings_ui::toggle(
                        interface,
                        tr!(echo_cancellation),
                        &mut self.settings.echo_cancellation,
                    )
                },
            );
            interface.separator();
            let noise_changed = settings_ui::row(
                interface,
                tr!(noise_suppression),
                tr!(reduces_background_noise_use_the_microphone_test_to_hear),
                |interface, width| {
                    noise_suppression_picker(interface, width, &mut self.settings.noise_suppression)
                },
            );
            interface.separator();
            let gain_changed = settings_ui::row(
                interface,
                tr!(automatic_gain),
                tr!(boosts_quiet_speech_and_limits_loud_peaks),
                |interface, _| {
                    settings_ui::toggle(
                        interface,
                        tr!(automatic_gain),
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
        });
        settings_ui::section(interface, tr!(voice_activation), |interface| {
            if crate::ui::voice_activation::controls(
                interface,
                &mut self.settings.voice_activation,
                self.settings.push_to_talk,
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, tr!(devices), |interface| {
            if settings_ui::row(interface, tr!(microphone), "", |interface, width| {
                device_picker(
                    interface,
                    "input",
                    width,
                    &mut self.settings.input_device,
                    &self.audio_devices.inputs,
                )
            }) {
                self.settings_changed_at = Some(Instant::now());
            }
            interface.separator();
            if settings_ui::row(
                interface,
                tr!(headphones_or_speakers),
                "",
                |interface, width| {
                    device_picker(
                        interface,
                        "output",
                        width,
                        &mut self.settings.output_device,
                        &self.audio_devices.outputs,
                    )
                },
            ) {
                self.settings_changed_at = Some(Instant::now());
            }
            interface.separator();
            self.draw_microphone_gain(interface);
            interface.small(tr!(applies_to_the_current_call_and_stream_audio));
            if interface
                .add_enabled(
                    self.audio_device_scan.is_none(),
                    egui::Button::new(tr!(refresh_devices)),
                )
                .clicked()
            {
                self.actions.push(Action::RefreshAudioDevices);
            }
        });
        settings_ui::section(interface, tr!(voice_transmission_mode), |interface| {
            let previous_shortcut = self.settings.talk_shortcut;
            let previous_mode = self.settings.push_to_talk;
            interface.horizontal_wrapped(|interface| {
                interface.selectable_value(
                    &mut self.settings.push_to_talk,
                    false,
                    tr!(open_microphone),
                );
                interface.selectable_value(
                    &mut self.settings.push_to_talk,
                    true,
                    tr!(push_to_talk),
                );
            });
            if self.settings.push_to_talk {
                interface.separator();
                settings_ui::row(
                    interface,
                    tr!(key),
                    if cfg!(windows) {
                        tr!(the_shortcut_also_works_while_a_game_has_focus)
                    } else {
                        tr!(the_shortcut_works_while_campfire_has_focus)
                    },
                    |interface, width| {
                        egui::ComboBox::from_id_salt("talk_key")
                            .width(width)
                            .selected_text(crate::talk_shortcut::label(self.settings.talk_shortcut))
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
                settings_ui::row(interface, tr!(modifiers), "", |interface, _| {
                    interface.horizontal_wrapped(|interface| {
                        interface.checkbox(&mut self.settings.talk_shortcut.control, "Ctrl");
                        interface.checkbox(&mut self.settings.talk_shortcut.alt, "Alt");
                        interface.checkbox(&mut self.settings.talk_shortcut.shift, "Shift");
                    });
                });
                settings_ui::row(interface, tr!(release_delay), "", |interface, width| {
                    interface.spacing_mut().slider_width = (width - 58.0).max(45.0);
                    interface.add(
                        egui::Slider::new(
                            &mut self.settings.talk_shortcut.release_delay_milliseconds,
                            0..=500,
                        )
                        .suffix(tr!(ms)),
                    );
                });
            }
            crate::talk_shortcut::normalize(&mut self.settings.talk_shortcut);
            if previous_shortcut != self.settings.talk_shortcut
                || previous_mode != self.settings.push_to_talk
            {
                self.settings_changed_at = Some(Instant::now());
            }
        });
        settings_ui::section(interface, tr!(microphone_test), |interface| {
            self.draw_microphone_check(interface);
        });
    }
}

fn noise_suppression_picker(
    interface: &mut egui::Ui,
    width: f32,
    selected: &mut NoiseSuppression,
) -> bool {
    let options = [
        (NoiseSuppression::Off, tr!(off)),
        (NoiseSuppression::Low, tr!(low)),
        (NoiseSuppression::Moderate, tr!(medium)),
        (NoiseSuppression::High, tr!(high)),
    ];
    let previous = *selected;
    let selected_label = options
        .iter()
        .find(|(level, _)| *level == previous)
        .map_or("", |(_, label)| *label);
    egui::ComboBox::from_id_salt("microphone_noise_suppression")
        .width(width)
        .selected_text(selected_label)
        .show_ui(interface, |interface| {
            for (level, label) in options {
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
    devices: &[AudioDevice],
) -> bool {
    let previous = selected.clone();
    let name = devices
        .iter()
        .find(|device| &device.id == selected)
        .map(|device| device.name.as_str())
        .unwrap_or(tr!(default));
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .truncate()
        .selected_text(name)
        .show_ui(interface, |interface| {
            interface.selectable_value(selected, String::new(), tr!(default));
            for device in devices {
                interface.selectable_value(selected, device.id.clone(), &device.name);
            }
        });
    *selected != previous
}
