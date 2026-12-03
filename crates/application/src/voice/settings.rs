use crate::{devices::AudioDevices, session::QueueUnavailable};
use serde::{Deserialize, Deserializer, Serialize};

const AUTOMATIC_GAIN_FLAG: u32 = 1 << 31;
const NOISE_ENABLED_FLAG: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
#[serde(rename_all = "snake_case")]
pub enum NoiseSuppressionAlgorithm {
    #[default]
    WebRtc,
    RnNoise,
    DeepFilterNet,
}

impl NoiseSuppressionAlgorithm {
    #[inline]
    fn decode(value: u32) -> Self {
        match value {
            value if value == Self::RnNoise as u32 => Self::RnNoise,
            value if value == Self::DeepFilterNet as u32 => Self::DeepFilterNet,
            _ => Self::WebRtc,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct NoiseSuppression {
    pub enabled: bool,
    pub algorithm: NoiseSuppressionAlgorithm,
    pub strength_percent: u8,
}

impl Default for NoiseSuppression {
    fn default() -> Self {
        Self {
            enabled: false,
            algorithm: NoiseSuppressionAlgorithm::WebRtc,
            strength_percent: Self::MAX_STRENGTH_PERCENT,
        }
    }
}

impl NoiseSuppression {
    pub const MAX_STRENGTH_PERCENT: u8 = 100;

    #[inline]
    pub fn normalize(&mut self) {
        self.strength_percent = self.strength_percent.min(Self::MAX_STRENGTH_PERCENT);
    }

    /// Keep the processing path and its delay at zero strength; only the
    /// explicit switch bypasses it. Moving the slider must not jump in time.
    #[inline]
    pub fn is_active(self) -> bool {
        self.enabled
    }
}

impl<'de> Deserialize<'de> for NoiseSuppression {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum LegacyLevel {
            Off,
            Low,
            Moderate,
            High,
        }

        fn default_strength() -> u8 {
            NoiseSuppression::MAX_STRENGTH_PERCENT
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Stored {
            Legacy(LegacyLevel),
            Current {
                #[serde(default)]
                enabled: bool,
                #[serde(default)]
                algorithm: NoiseSuppressionAlgorithm,
                #[serde(default = "default_strength")]
                strength_percent: u8,
            },
        }

        let mut settings = match Stored::deserialize(deserializer)? {
            Stored::Legacy(level) => Self {
                enabled: !matches!(level, LegacyLevel::Off),
                strength_percent: match level {
                    LegacyLevel::Low => 33,
                    LegacyLevel::Moderate => 67,
                    LegacyLevel::High | LegacyLevel::Off => 100,
                },
                ..Self::default()
            },
            Stored::Current {
                enabled,
                algorithm,
                strength_percent,
            } => Self {
                enabled,
                algorithm,
                strength_percent,
            },
        };
        settings.normalize();
        Ok(settings)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureEffects {
    pub noise_suppression: NoiseSuppression,
    pub automatic_gain: bool,
}

impl CaptureEffects {
    #[inline]
    pub fn encode(mut self) -> u32 {
        self.noise_suppression.normalize();
        let gain_flag = if self.automatic_gain {
            AUTOMATIC_GAIN_FLAG
        } else {
            0
        };
        u32::from(self.noise_suppression.enabled)
            | (self.noise_suppression.algorithm as u32) << 1
            | u32::from(self.noise_suppression.strength_percent) << 8
            | gain_flag
    }

    #[inline]
    pub fn decode(value: u32) -> Self {
        let mut effects = Self {
            noise_suppression: NoiseSuppression {
                enabled: value & NOISE_ENABLED_FLAG != 0,
                algorithm: NoiseSuppressionAlgorithm::decode((value >> 1) & 0b11),
                strength_percent: ((value >> 8) & 0x7f) as u8,
            },
            automatic_gain: value & AUTOMATIC_GAIN_FLAG != 0,
        };
        effects.noise_suppression.normalize();
        effects
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceActivation {
    pub enabled: bool,
    pub threshold_decibels: i16,
    pub release_milliseconds: u16,
}

impl Default for VoiceActivation {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_decibels: -45,
            release_milliseconds: 200,
        }
    }
}

impl VoiceActivation {
    pub const THRESHOLD_RANGE: std::ops::RangeInclusive<i16> = -60..=-10;
    pub const MAX_RELEASE_MILLISECONDS: u16 = 1000;

    #[inline]
    pub fn normalize(&mut self) {
        self.threshold_decibels = self
            .threshold_decibels
            .clamp(*Self::THRESHOLD_RANGE.start(), *Self::THRESHOLD_RANGE.end());
        self.release_milliseconds = self
            .release_milliseconds
            .min(Self::MAX_RELEASE_MILLISECONDS);
    }

    // One atomic value keeps configuration changes coherent in the audio callback.
    #[inline]
    pub fn encode(mut self) -> u32 {
        self.normalize();
        (u32::from(self.enabled) << 31)
            | (self.threshold_decibels.unsigned_abs() as u32) << 16
            | u32::from(self.release_milliseconds)
    }

    #[inline]
    pub fn decode(value: u32) -> Self {
        let mut preferences = Self {
            enabled: value >> 31 != 0,
            threshold_decibels: -((value >> 16 & 0xff) as i16),
            release_milliseconds: (value & 0xffff) as u16,
        };
        preferences.normalize();
        preferences
    }
}

pub const MAX_MICROPHONE_GAIN_PERCENT: u16 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputProcessing {
    pub gain_percent: u16,
    pub echo_cancellation: bool,
    pub effects: CaptureEffects,
    pub activation: VoiceActivation,
}

/// The profile fields owned by the voice settings editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub input_device: String,
    pub output_device: String,
    pub processing: InputProcessing,
    pub push_to_talk: bool,
    pub shortcut: crate::profile::preferences::TalkShortcut,
}

impl Preferences {
    /// Push-to-talk owns transmission gating while it is enabled.
    pub fn effective_processing(&self) -> InputProcessing {
        let mut processing = self.processing;
        processing.activation.enabled &= !self.push_to_talk;
        processing
    }

    pub fn normalize(&mut self) {
        self.processing.gain_percent = self
            .processing
            .gain_percent
            .min(MAX_MICROPHONE_GAIN_PERCENT);
        self.processing.activation.normalize();
        self.processing.effects.noise_suppression.normalize();
        self.shortcut.normalize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveError {
    InputDevice,
    OutputDevice,
    Persist,
    WorkspaceClosed,
}

/// Meter for the active input or the private local monitor, as a percentage of full scale.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct MicrophoneLevel {
    pub percent: u8,
    pub limiting: bool,
}

/// Latest observation from a local audio loopback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorState {
    Starting,
    Listening(MicrophoneLevel),
    Finished,
    DeviceFailed,
    MicrophoneInCall,
}

/// Dropping the handle cancels the local check, including a queued startup.
pub trait MicrophoneMonitor {
    fn state(&self) -> MonitorState;
    fn set_processing(&self, processing: InputProcessing);
}

/// Scan available devices and save voice preferences through the running profile owner.
pub trait Workspace {
    fn input_level(&self) -> MicrophoneLevel;
    fn check_microphone(
        &self,
        draft: &Preferences,
    ) -> Result<Box<dyn MicrophoneMonitor>, QueueUnavailable>;
    fn refresh_devices(&mut self) -> Result<(), ScanError>;
    fn poll_devices(&mut self) -> Option<Result<AudioDevices, ScanError>>;
    fn save_voice_preferences(&mut self, preferences: Preferences) -> Result<(), QueueUnavailable>;
    fn poll_voice_preferences_save(&mut self) -> Option<Result<(), SaveError>>;
}

#[cfg(test)]
mod tests;
