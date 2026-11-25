use campfire_application::{
    devices::{AudioDevice, AudioDevices},
    voice::settings::{
        MAX_MICROPHONE_GAIN_PERCENT, NoiseSuppression, Preferences, SaveError, VoiceActivation,
        Workspace,
    },
};
use iced::{
    Element, Length,
    widget::{button, checkbox, column, pick_list, slider, text},
};
use std::fmt;

#[derive(Clone, Copy)]
pub struct VoiceSettingsCopy {
    pub title: &'static str,
    pub input: &'static str,
    pub output: &'static str,
    pub default_device: &'static str,
    pub refresh: &'static str,
    pub scanning: &'static str,
    pub scan_failed: &'static str,
    pub gain: &'static str,
    pub echo: &'static str,
    pub noise: &'static str,
    pub noise_levels: [&'static str; 4],
    pub automatic_gain: &'static str,
    pub activation: &'static str,
    pub threshold: &'static str,
    pub release: &'static str,
    pub save: &'static str,
    pub saving: &'static str,
    pub saved: &'static str,
    pub save_failed: &'static str,
    pub input_failed: &'static str,
    pub output_failed: &'static str,
    pub blocked_ptt: &'static str,
    pub disable_ptt: &'static str,
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    Refresh,
    SelectInput(String),
    SelectOutput(String),
    Gain(u16),
    Echo(bool),
    Noise(NoiseSuppression),
    AutomaticGain(bool),
    Activation(bool),
    Threshold(i16),
    Release(u16),
    DisablePushToTalk,
    Save,
}

pub(super) struct Panel {
    copy: VoiceSettingsCopy,
    saved: Preferences,
    draft: Preferences,
    inputs: Vec<DeviceChoice>,
    outputs: Vec<DeviceChoice>,
    noise_levels: [NoiseChoice; 4],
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
            noise_levels: noise_choices(copy.noise_levels),
            copy,
            scanning: false,
            scan_failed: false,
            save_status: SaveStatus::Editing,
        }
    }

    pub(super) fn set_copy(&mut self, copy: VoiceSettingsCopy) {
        self.copy = copy;
        self.noise_levels = noise_choices(copy.noise_levels);
        self.inputs[0].name = copy.default_device.into();
        self.outputs[0].name = copy.default_device.into();
    }

    pub(super) fn open(&mut self, workspace: &mut impl Workspace) {
        self.refresh(workspace);
    }

    pub(super) fn close(&mut self) {
        if self.save_status != SaveStatus::Saving {
            self.draft.clone_from(&self.saved);
            self.save_status = SaveStatus::Editing;
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.save_status == SaveStatus::Saving
    }

    pub(super) fn poll(&mut self, workspace: &mut impl Workspace) {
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
        if self.save_status == SaveStatus::Saving {
            return;
        }
        let processing = &mut self.draft.processing;
        match message {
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
            Message::Noise(value) => processing.effects.noise_suppression = value,
            Message::AutomaticGain(enabled) => processing.effects.automatic_gain = enabled,
            Message::Activation(enabled) => processing.activation.enabled = enabled,
            Message::Threshold(value) => processing.activation.threshold_decibels = value,
            Message::Release(value) => processing.activation.release_milliseconds = value,
            Message::DisablePushToTalk => self.draft.push_to_talk = false,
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
        let selected_noise = self
            .noise_levels
            .iter()
            .find(|choice| choice.value == processing.effects.noise_suppression);
        let mut form = column![
            text(copy.title).size(25),
            text(copy.input),
            device_picker(&self.inputs, &self.draft.input_device, Message::SelectInput),
            text(copy.output),
            device_picker(
                &self.outputs,
                &self.draft.output_device,
                Message::SelectOutput
            ),
            button(if self.scanning {
                copy.scanning
            } else {
                copy.refresh
            })
            .on_press_maybe((!self.scanning && editable).then_some(Message::Refresh)),
        ]
        .spacing(12);
        if self.scan_failed {
            form = form.push(text(copy.scan_failed));
        }
        form = form.extend([
            text(format!("{} · {}%", copy.gain, processing.gain_percent)).into(),
            slider(
                0..=MAX_MICROPHONE_GAIN_PERCENT,
                processing.gain_percent,
                Message::Gain,
            )
            .into(),
            checkbox(processing.echo_cancellation)
                .label(copy.echo)
                .on_toggle_maybe(editable.then_some(Message::Echo))
                .into(),
            text(copy.noise).into(),
            pick_list(
                self.noise_levels.as_slice(),
                selected_noise,
                |choice: NoiseChoice| Message::Noise(choice.value),
            )
            .width(Length::Fill)
            .into(),
            checkbox(processing.effects.automatic_gain)
                .label(copy.automatic_gain)
                .on_toggle_maybe(editable.then_some(Message::AutomaticGain))
                .into(),
        ]);
        if self.draft.push_to_talk {
            form = form.push(text(copy.blocked_ptt)).push(
                button(copy.disable_ptt)
                    .on_press_maybe(editable.then_some(Message::DisablePushToTalk)),
            );
        } else {
            form = form.push(
                checkbox(processing.activation.enabled)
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
                    .into(),
                    text(format!(
                        "{} · {} ms",
                        copy.release, processing.activation.release_milliseconds
                    ))
                    .into(),
                    slider(
                        0..=VoiceActivation::MAX_RELEASE_MILLISECONDS,
                        processing.activation.release_milliseconds,
                        Message::Release,
                    )
                    .into(),
                ]);
            }
        }
        form = form.push(
            button(if saving { copy.saving } else { copy.save })
                .on_press_maybe((editable && self.draft != self.saved).then_some(Message::Save)),
        );
        let feedback = match self.save_status {
            SaveStatus::Saved => Some(copy.saved),
            SaveStatus::Failed(SaveError::InputDevice) => Some(copy.input_failed),
            SaveStatus::Failed(SaveError::OutputDevice) => Some(copy.output_failed),
            SaveStatus::Failed(SaveError::Persist | SaveError::WorkspaceClosed)
            | SaveStatus::QueueUnavailable => Some(copy.save_failed),
            SaveStatus::Editing | SaveStatus::Saving => None,
        };
        if let Some(feedback) = feedback {
            form = form.push(text(feedback));
        }
        form.max_width(540).width(Length::Fill).into()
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
    selected: &'a str,
    on_select: fn(String) -> Message,
) -> Element<'a, Message> {
    pick_list(
        choices,
        choices.iter().find(|device| device.id == selected),
        move |selected: DeviceChoice| on_select(selected.id),
    )
    .placeholder(selected)
    .width(Length::Fill)
    .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct NoiseChoice {
    value: NoiseSuppression,
    label: &'static str,
}

impl fmt::Display for NoiseChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label)
    }
}

fn noise_choices(labels: [&'static str; 4]) -> [NoiseChoice; 4] {
    let [off, low, moderate, high] = labels;
    [
        NoiseChoice {
            value: NoiseSuppression::Off,
            label: off,
        },
        NoiseChoice {
            value: NoiseSuppression::Low,
            label: low,
        },
        NoiseChoice {
            value: NoiseSuppression::Moderate,
            label: moderate,
        },
        NoiseChoice {
            value: NoiseSuppression::High,
            label: high,
        },
    ]
}
