use super::super::appearance;
use crate::localization::tr;
use campfire_application::{
    devices::{AudioDevice, AudioDevices},
    voice::settings::{
        MAX_MICROPHONE_GAIN_PERCENT, MicrophoneMonitor, MonitorState, NoiseSuppression,
        NoiseSuppressionAlgorithm, Preferences, SaveError, VoiceActivation, Workspace,
    },
};
use iced::{
    Alignment, Element, Length,
    widget::{
        button, checkbox, column, container, pick_list, progress_bar, row, rule, scrollable,
        slider, text,
    },
};
use std::fmt;

mod disabled;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub struct VoiceSettingsCopy {
    pub title: &'static str,
    pub input: &'static str,
    pub output: &'static str,
    pub default_device: &'static str,
    pub unavailable_device: &'static str,
    pub refresh: &'static str,
    pub scanning: &'static str,
    pub scan_failed: &'static str,
    pub gain: &'static str,
    pub echo: &'static str,
    pub noise: &'static str,
    pub noise_algorithm: &'static str,
    pub noise_strength: &'static str,
    pub noise_hint: &'static str,
    pub automatic_gain: &'static str,
    pub activation: &'static str,
    pub threshold: &'static str,
    pub release: fn(u16) -> String,
    pub save: &'static str,
    pub saving: &'static str,
    pub saved: &'static str,
    pub save_failed: &'static str,
    pub input_failed: &'static str,
    pub output_failed: &'static str,
    pub monitor_label: &'static str,
    pub level: &'static str,
    pub limiting: &'static str,
    pub connecting: &'static str,
    pub check: &'static str,
    pub check_hint: &'static str,
    pub stop: &'static str,
    pub check_finished: &'static str,
    pub check_failed: &'static str,
    pub check_busy: &'static str,
    pub push_to_talk: &'static str,
    pub talk_key: &'static str,
    pub special_keys: [&'static str; 5],
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    ToggleMonitor,
    Refresh,
    SelectInput(String),
    SelectOutput(String),
    Gain(u16),
    Echo(bool),
    NoiseEnabled(bool),
    NoiseAlgorithm(NoiseSuppressionAlgorithm),
    NoiseStrength(u8),
    AutomaticGain(bool),
    Activation(bool),
    Threshold(i16),
    Release(u16),
    PushToTalk(bool),
    TalkKey(u16),
    TalkCtrl(bool),
    TalkAlt(bool),
    TalkShift(bool),
    TalkDelay(u16),
    Save,
}

pub(super) struct Panel {
    copy: VoiceSettingsCopy,
    saved: Preferences,
    draft: Preferences,
    inputs: Vec<DeviceChoice>,
    outputs: Vec<DeviceChoice>,
    noise_algorithms: [NoiseChoice; 3],
    talk_keys: Vec<TalkKey>,
    in_voice: bool,
    call_level: campfire_application::voice::settings::MicrophoneLevel,
    monitor: Option<Box<dyn MicrophoneMonitor>>,
    monitor_state: Option<MonitorState>,
    scanning: bool,
    scan_failed: bool,
    save_status: SaveStatus,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveStatus {
    Editing,
    Saving,
    Saved,
    Failed(SaveError),
    QueueUnavailable,
}

impl Panel {
    pub(super) fn new(mut preferences: Preferences, copy: VoiceSettingsCopy) -> Self {
        preferences.normalize();
        Self {
            saved: preferences.clone(),
            draft: preferences,
            inputs: device_choices(copy.default_device, Vec::new()),
            outputs: device_choices(copy.default_device, Vec::new()),
            noise_algorithms: noise_choices(),
            talk_keys: talk_keys(&copy),
            copy,
            in_voice: false,
            call_level: Default::default(),
            monitor: None,
            monitor_state: None,
            scanning: false,
            scan_failed: false,
            save_status: SaveStatus::Editing,
        }
    }

    pub(super) fn set_copy(&mut self, copy: VoiceSettingsCopy) {
        self.copy = copy;
        self.talk_keys = talk_keys(&copy);
        self.inputs[0].name = copy.default_device.into();
        self.outputs[0].name = copy.default_device.into();
    }

    pub(super) fn talk_binding(
        &self,
    ) -> Option<campfire_application::profile::preferences::TalkShortcut> {
        self.saved.push_to_talk.then_some(self.saved.shortcut)
    }

    pub(super) fn set_in_voice(&mut self, in_voice: bool) {
        self.in_voice = in_voice;
        if in_voice && self.monitor.is_some() {
            self.cancel_monitor();
        }
    }

    pub(super) fn open(&mut self, workspace: &mut impl Workspace) {
        self.refresh(workspace);
    }

    pub(super) fn needs_poll(&self, visible: bool) -> bool {
        (self.in_voice && visible) || self.scanning || self.is_saving() || self.monitor.is_some()
    }

    pub(super) fn cancel_monitor(&mut self) {
        self.monitor = None;
        self.monitor_state = None;
    }

    pub(super) fn close(&mut self) {
        self.cancel_monitor();
        if self.save_status != SaveStatus::Saving {
            self.draft.clone_from(&self.saved);
            self.save_status = SaveStatus::Editing;
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.save_status == SaveStatus::Saving
    }

    pub(super) fn poll(&mut self, workspace: &mut impl Workspace, visible: bool) {
        if self.in_voice && visible {
            self.call_level = workspace.input_level();
        }
        if let Some(check) = &self.monitor {
            let state = check.state();
            self.monitor_state = Some(state);
            if !matches!(state, MonitorState::Starting | MonitorState::Listening(_)) {
                self.monitor = None;
            }
        }
        if self.scanning
            && let Some(result) = workspace.poll_devices()
        {
            self.scanning = false;
            match result {
                Ok(AudioDevices { inputs, outputs }) => {
                    self.scan_failed = false;
                    self.inputs = device_choices(self.copy.default_device, inputs);
                    self.outputs = device_choices(self.copy.default_device, outputs);
                }
                Err(_) => self.scan_failed = true,
            }
        }
        if self.save_status == SaveStatus::Saving
            && let Some(result) = workspace.poll_voice_preferences_save()
        {
            self.save_status = match result {
                Ok(()) => {
                    self.saved.clone_from(&self.draft);
                    SaveStatus::Saved
                }
                Err(error) => SaveStatus::Failed(error),
            };
        }
    }

    pub(super) fn update(&mut self, workspace: &mut impl Workspace, message: Message) {
        if self.save_status == SaveStatus::Saving
            && !(matches!(message, Message::ToggleMonitor) && self.monitor.is_some())
        {
            return;
        }
        let devices_changed = matches!(message, Message::SelectInput(_) | Message::SelectOutput(_));
        let processing = &mut self.draft.processing;
        match message {
            Message::ToggleMonitor => {
                if self.monitor.take().is_some() {
                    self.monitor_state = Some(MonitorState::Finished);
                } else if !self.in_voice {
                    match workspace.check_microphone(&self.draft) {
                        Ok(check) => {
                            self.monitor = Some(check);
                            self.monitor_state = Some(MonitorState::Starting);
                        }
                        Err(_) => self.monitor_state = Some(MonitorState::DeviceFailed),
                    }
                }
                return;
            }
            Message::Refresh => {
                self.refresh(workspace);
                return;
            }
            Message::Save => {
                self.draft.normalize();
                if self.draft != self.saved {
                    self.save_status =
                        if workspace.save_voice_preferences(self.draft.clone()).is_ok() {
                            SaveStatus::Saving
                        } else {
                            SaveStatus::QueueUnavailable
                        };
                }
                return;
            }
            Message::SelectInput(id) => self.draft.input_device = id,
            Message::SelectOutput(id) => self.draft.output_device = id,
            Message::Gain(value) => processing.gain_percent = value,
            Message::Echo(enabled) => processing.echo_cancellation = enabled,
            Message::NoiseEnabled(enabled) => {
                processing.effects.noise_suppression.enabled = enabled;
            }
            Message::NoiseAlgorithm(algorithm) => {
                if !processing.effects.noise_suppression.enabled {
                    return;
                }
                processing.effects.noise_suppression.algorithm = algorithm;
            }
            Message::NoiseStrength(strength) => {
                if !processing.effects.noise_suppression.enabled {
                    return;
                }
                processing.effects.noise_suppression.strength_percent =
                    strength.min(NoiseSuppression::MAX_STRENGTH_PERCENT);
            }
            Message::AutomaticGain(enabled) => processing.effects.automatic_gain = enabled,
            Message::Activation(enabled) => processing.activation.enabled = enabled,
            Message::Threshold(value) => processing.activation.threshold_decibels = value,
            Message::Release(value) => processing.activation.release_milliseconds = value,
            Message::PushToTalk(value) => self.draft.push_to_talk = value,
            Message::TalkKey(key) => self.draft.shortcut.virtual_key = key,
            Message::TalkCtrl(pressed) => self.draft.shortcut.control = pressed,
            Message::TalkShift(pressed) => self.draft.shortcut.shift = pressed,
            Message::TalkAlt(pressed) => self.draft.shortcut.alt = pressed,
            Message::TalkDelay(delay) => self.draft.shortcut.release_delay_milliseconds = delay,
        }
        if devices_changed {
            self.monitor = None;
            self.monitor_state = None;
        } else if let Some(monitor) = &self.monitor {
            monitor.set_processing(self.draft.effective_processing());
        }
        self.save_status = SaveStatus::Editing;
    }

    fn refresh(&mut self, workspace: &mut impl Workspace) {
        if !self.scanning {
            self.scanning = workspace.refresh_devices().is_ok();
            self.scan_failed = !self.scanning;
        }
    }

    pub(super) fn view(&self) -> Element<'_, Message> {
        let copy = self.copy;
        let processing = self.draft.processing;
        let saving = self.save_status == SaveStatus::Saving;
        let editable = !saving;
        let missing_device = if self.scanning {
            copy.scanning
        } else {
            copy.unavailable_device
        };
        let mut form = column![
            row![
                text(copy.input).width(108),
                device_picker(
                    &self.inputs,
                    &self.draft.input_device,
                    missing_device,
                    Message::SelectInput
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            row![
                text(copy.output).width(108),
                device_picker(
                    &self.outputs,
                    &self.draft.output_device,
                    missing_device,
                    Message::SelectOutput
                ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            rule::horizontal(1).style(appearance::rule_style),
        ]
        .spacing(12);
        form = form
            .push(
                row![
                    text(copy.monitor_label).width(Length::Fill),
                    button(if self.monitor.is_some() {
                        copy.stop
                    } else {
                        copy.check
                    })
                    .style(appearance::quiet)
                    .on_press_maybe(
                        (!self.in_voice && (editable || self.monitor.is_some()))
                            .then_some(Message::ToggleMonitor),
                    ),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .push(
                text(if self.in_voice {
                    copy.check_busy
                } else {
                    copy.check_hint
                })
                .size(13)
                .color(appearance::MUTED),
            );
        match self.monitor_state {
            Some(MonitorState::Listening(_)) => {}
            Some(MonitorState::Starting) => form = form.push(text(copy.connecting)),
            Some(MonitorState::Finished) => form = form.push(text(copy.check_finished)),
            Some(MonitorState::DeviceFailed) => form = form.push(text(copy.check_failed)),
            Some(MonitorState::MicrophoneInCall) => form = form.push(text(copy.check_busy)),
            None => {}
        }
        let level = if self.in_voice {
            Some(self.call_level)
        } else if let Some(MonitorState::Listening(level)) = self.monitor_state {
            Some(level)
        } else {
            None
        };
        if let Some(level) = level {
            form = form.push(text(copy.level)).push(
                progress_bar(0.0..=100.0, f32::from(level.percent))
                    .girth(10)
                    .style(|theme: &iced::Theme| progress_bar::Style {
                        background: appearance::input(theme).into(),
                        bar: appearance::accent(theme, button::Status::Active)
                            .background
                            .unwrap_or_else(|| theme.palette().primary.into()),
                        border: iced::border::rounded(5)
                            .width(1)
                            .color(appearance::divider(theme)),
                    }),
            );
            if level.limiting {
                form = form.push(text(copy.limiting));
            }
        }
        if self.scan_failed {
            form = form.push(text(copy.scan_failed));
        }
        form = form.extend([
            rule::horizontal(1).style(appearance::rule_style).into(),
            row![
                text(copy.gain).width(Length::Fill),
                text(format!("{}%", processing.gain_percent)).color(appearance::MUTED),
            ]
            .align_y(Alignment::Center)
            .into(),
            slider(
                0..=MAX_MICROPHONE_GAIN_PERCENT,
                processing.gain_percent,
                Message::Gain,
            )
            .style(appearance::fields::slider)
            .into(),
            checkbox(processing.echo_cancellation)
                .style(appearance::fields::checkbox)
                .label(copy.echo)
                .on_toggle_maybe(editable.then_some(Message::Echo))
                .into(),
            checkbox(processing.effects.automatic_gain)
                .style(appearance::fields::checkbox)
                .label(copy.automatic_gain)
                .on_toggle_maybe(editable.then_some(Message::AutomaticGain))
                .into(),
            self.noise_controls(editable),
        ]);
        form = form
            .push(rule::horizontal(1).style(appearance::rule_style))
            .push(
                checkbox(self.draft.push_to_talk)
                    .style(appearance::fields::checkbox)
                    .label(copy.push_to_talk)
                    .on_toggle_maybe(editable.then_some(Message::PushToTalk)),
            );
        if self.draft.push_to_talk {
            let binding = self.draft.shortcut;
            let selected = self
                .talk_keys
                .iter()
                .find(|item| item.code == binding.virtual_key);
            form = form
                .push(text(copy.talk_key))
                .push(
                    pick_list(self.talk_keys.as_slice(), selected, |item: TalkKey| {
                        Message::TalkKey(item.code)
                    })
                    .style(appearance::fields::pick_list)
                    .menu_style(appearance::fields::pick_menu),
                )
                .push(
                    iced::widget::row![
                        checkbox(binding.control)
                            .style(appearance::fields::checkbox)
                            .label(tr!(shortcut_key_ctrl))
                            .on_toggle(Message::TalkCtrl),
                        checkbox(binding.alt)
                            .style(appearance::fields::checkbox)
                            .label(tr!(shortcut_key_alt))
                            .on_toggle(Message::TalkAlt),
                        checkbox(binding.shift)
                            .style(appearance::fields::checkbox)
                            .label(tr!(shortcut_key_shift))
                            .on_toggle(Message::TalkShift),
                    ]
                    .spacing(12),
                )
                .push(text((copy.release)(binding.release_delay_milliseconds)))
                .push(
                    slider(
                        0..=500,
                        binding.release_delay_milliseconds,
                        Message::TalkDelay,
                    )
                    .style(appearance::fields::slider),
                );
        } else {
            form = form.push(
                checkbox(processing.activation.enabled)
                    .style(appearance::fields::checkbox)
                    .label(copy.activation)
                    .on_toggle_maybe(editable.then_some(Message::Activation)),
            );
            if processing.activation.enabled {
                form = form.extend([
                    text(format!(
                        "{} · {}",
                        copy.threshold, processing.activation.threshold_decibels
                    ))
                    .into(),
                    slider(
                        VoiceActivation::THRESHOLD_RANGE,
                        processing.activation.threshold_decibels,
                        Message::Threshold,
                    )
                    .style(appearance::fields::slider)
                    .into(),
                    text((copy.release)(processing.activation.release_milliseconds)).into(),
                    slider(
                        0..=VoiceActivation::MAX_RELEASE_MILLISECONDS,
                        processing.activation.release_milliseconds,
                        Message::Release,
                    )
                    .style(appearance::fields::slider)
                    .into(),
                ]);
            }
        }
        let feedback = match self.save_status {
            SaveStatus::Saved => Some(copy.saved),
            SaveStatus::Failed(SaveError::InputDevice) => Some(copy.input_failed),
            SaveStatus::Failed(SaveError::OutputDevice) => Some(copy.output_failed),
            SaveStatus::Failed(SaveError::Persist | SaveError::WorkspaceClosed)
            | SaveStatus::QueueUnavailable => Some(copy.save_failed),
            SaveStatus::Editing | SaveStatus::Saving => None,
        };
        column![
            container(
                row![
                    text(copy.title).size(21).width(Length::Fill),
                    button(if self.scanning {
                        copy.scanning
                    } else {
                        copy.refresh
                    })
                    .style(appearance::quiet)
                    .on_press_maybe((!self.scanning && editable).then_some(Message::Refresh)),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([16, 20]),
            scrollable(container(form.width(Length::Fill)).padding([0, 20]))
                .style(appearance::fields::scrollable)
                .height(Length::Fill),
            rule::horizontal(1).style(appearance::rule_style),
            container(
                row![
                    text(feedback.unwrap_or("")).size(13).width(Length::Fill),
                    button(if saving { copy.saving } else { copy.save })
                        .style(appearance::accent)
                        .padding([8, 14])
                        .on_press_maybe(
                            (editable && self.draft != self.saved).then_some(Message::Save)
                        ),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([12, 20]),
        ]
        .height(Length::Fill)
        .into()
    }

    fn noise_controls(&self, editable: bool) -> Element<'_, Message> {
        let copy = self.copy;
        let noise = self.draft.processing.effects.noise_suppression;
        let enabled = editable && noise.enabled;
        let selected = self
            .noise_algorithms
            .iter()
            .find(|choice| choice.value == noise.algorithm);
        let foreground = if enabled {
            appearance::MUTED
        } else {
            appearance::DISABLED
        };
        let algorithm = pick_list(
            self.noise_algorithms.as_slice(),
            selected,
            |choice: NoiseChoice| Message::NoiseAlgorithm(choice.value),
        )
        .style(move |theme, status| {
            let mut style = appearance::fields::pick_list(theme, status);
            if !enabled {
                style.text_color = appearance::DISABLED;
                style.handle_color = appearance::DISABLED;
            }
            style
        })
        .menu_style(appearance::fields::pick_menu)
        .width(Length::Fill);
        let strength = slider(
            0..=NoiseSuppression::MAX_STRENGTH_PERCENT,
            noise.strength_percent,
            Message::NoiseStrength,
        )
        .style(move |theme, status| {
            let mut style = appearance::fields::slider(theme, status);
            if !enabled {
                style.rail.backgrounds.0 = appearance::DISABLED.into();
                style.handle.background = appearance::DISABLED.into();
            }
            style
        });
        let controls = column![
            row![
                text(copy.noise_algorithm).color(foreground).width(108),
                algorithm,
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            row![
                text(copy.noise_strength)
                    .color(foreground)
                    .width(Length::Fill),
                text(format!("{}%", noise.strength_percent)).color(foreground),
            ]
            .align_y(Alignment::Center),
            strength,
        ]
        .spacing(8);
        container(
            column![
                checkbox(noise.enabled)
                    .style(appearance::fields::checkbox)
                    .label(copy.noise)
                    .on_toggle_maybe(editable.then_some(Message::NoiseEnabled)),
                disabled::when(!enabled, controls.into()),
                text(copy.noise_hint).size(12).color(appearance::MUTED),
            ]
            .spacing(10),
        )
        .padding(12)
        .style(|theme| container::Style {
            border: iced::border::rounded(10)
                .width(1)
                .color(appearance::divider(theme)),
            ..Default::default()
        })
        .width(Length::Fill)
        .into()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct DeviceChoice {
    id: String,
    name: String,
}

impl fmt::Display for DeviceChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

fn device_choices(default_device: &'static str, devices: Vec<AudioDevice>) -> Vec<DeviceChoice> {
    let mut choices = Vec::with_capacity(devices.len() + 1);
    choices.push(DeviceChoice {
        id: String::new(),
        name: default_device.into(),
    });
    choices.extend(devices.into_iter().map(|device| DeviceChoice {
        id: device.id,
        name: device.name,
    }));
    choices
}

fn device_picker<'a>(
    choices: &'a [DeviceChoice],
    selected: &str,
    missing_device: &str,
    on_select: fn(String) -> Message,
) -> Element<'a, Message> {
    pick_list(
        choices,
        choices.iter().find(|device| device.id == selected),
        move |selected: DeviceChoice| on_select(selected.id),
    )
    .style(appearance::fields::pick_list)
    .menu_style(appearance::fields::pick_menu)
    .placeholder(missing_device)
    .width(Length::Fill)
    .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct NoiseChoice {
    value: NoiseSuppressionAlgorithm,
    label: &'static str,
}

impl fmt::Display for NoiseChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label)
    }
}

fn noise_choices() -> [NoiseChoice; 3] {
    [
        NoiseChoice {
            value: NoiseSuppressionAlgorithm::WebRtc,
            label: "WebRTC",
        },
        NoiseChoice {
            value: NoiseSuppressionAlgorithm::RnNoise,
            label: "RNNoise",
        },
        NoiseChoice {
            value: NoiseSuppressionAlgorithm::DeepFilterNet,
            label: "DeepFilterNet",
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TalkKey {
    code: u16,
    name: String,
}

impl fmt::Display for TalkKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

fn talk_keys(copy: &VoiceSettingsCopy) -> Vec<TalkKey> {
    let mut keys: Vec<_> = (1..=12)
        .filter(|n| *n != 11)
        .map(|n| TalkKey {
            code: 0x6f + n,
            name: format!("F{n}"),
        })
        .collect();
    keys.extend((b'A'..=b'Z').chain(b'0'..=b'9').map(|key| TalkKey {
        code: key.into(),
        name: char::from(key).into(),
    }));
    keys.extend(
        [0x20, 0xa3, 0xa5, 0x05, 0x06]
            .into_iter()
            .zip(copy.special_keys)
            .map(|(code, name)| TalkKey {
                code,
                name: name.into(),
            }),
    );
    keys
}
