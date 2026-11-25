use serde::{Deserialize, Serialize};

const AUTOMATIC_GAIN_FLAG: u8 = 1 << 7;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
#[serde(rename_all = "snake_case")]
pub enum NoiseSuppression {
    #[default]
    Off,
    Low,
    Moderate,
    High,
}

impl NoiseSuppression {
    #[inline]
    fn decode(value: u8) -> Self {
        match value {
            value if value == Self::Low as u8 => Self::Low,
            value if value == Self::Moderate as u8 => Self::Moderate,
            value if value == Self::High as u8 => Self::High,
            _ => Self::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureEffects {
    pub noise_suppression: NoiseSuppression,
    pub automatic_gain: bool,
}

impl CaptureEffects {
    #[inline]
    pub fn encode(self) -> u8 {
        let gain_flag = if self.automatic_gain {
            AUTOMATIC_GAIN_FLAG
        } else {
            0
        };
        self.noise_suppression as u8 | gain_flag
    }

    #[inline]
    pub fn decode(value: u8) -> Self {
        Self {
            noise_suppression: NoiseSuppression::decode(value & !AUTOMATIC_GAIN_FLAG),
            automatic_gain: value & AUTOMATIC_GAIN_FLAG != 0,
        }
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
    #[inline]
    pub fn normalize(&mut self) {
        self.threshold_decibels = self.threshold_decibels.clamp(-60, -10);
        self.release_milliseconds = self.release_milliseconds.min(1000);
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

pub struct InputProcessing {
    pub gain_percent: u16,
    pub echo_cancellation: bool,
    pub effects: CaptureEffects,
    pub activation: VoiceActivation,
}
