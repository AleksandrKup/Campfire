use eframe::egui;
use serde::{Deserialize, Serialize};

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
    pub fn normalize(&mut self) {
        self.threshold_decibels = self.threshold_decibels.clamp(-60, -10);
        self.release_milliseconds = self.release_milliseconds.min(1000);
    }

    // One atomic value keeps configuration changes coherent in the audio callback.
    pub fn encode(mut self) -> u32 {
        self.normalize();
        (u32::from(self.enabled) << 31)
            | (self.threshold_decibels.unsigned_abs() as u32) << 16
            | u32::from(self.release_milliseconds)
    }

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

#[derive(Default)]
pub struct ActivationGate {
    previous: Option<VoiceActivation>,
    release_packets: u16,
}

impl ActivationGate {
    pub fn reset(&mut self) {
        self.release_packets = 0;
        self.previous = None;
    }

    pub fn permits_packet(&mut self, samples: &[i16], preferences: VoiceActivation) -> bool {
        if self.previous != Some(preferences) {
            self.release_packets = 0;
            self.previous = Some(preferences);
        }
        if !preferences.enabled {
            return true;
        }
        if samples.is_empty() {
            return false;
        }
        let mean_square = samples
            .iter()
            .map(|sample| (f64::from(*sample) / 32767.0).powi(2))
            .sum::<f64>()
            / samples.len() as f64;
        let threshold = 10.0_f64.powf(f64::from(preferences.threshold_decibels) / 20.0);
        if mean_square >= threshold * threshold {
            // Voice packets contain exactly 20 ms of audio.
            self.release_packets = preferences.release_milliseconds.div_ceil(20);
            return true;
        }
        if self.release_packets > 0 {
            self.release_packets -= 1;
            return true;
        }
        false
    }
}

pub fn controls(
    interface: &mut egui::Ui,
    preferences: &mut VoiceActivation,
    push_to_talk: bool,
) -> bool {
    let previous = *preferences;
    interface.add_enabled_ui(!push_to_talk, |interface| {
        interface.checkbox(&mut preferences.enabled, "Активация по уровню голоса");
        interface.add_enabled_ui(preferences.enabled, |interface| {
            interface.add(
                egui::Slider::new(&mut preferences.threshold_decibels, -60..=-10)
                    .text("Порог, дБFS")
                    .suffix(" дБ"),
            );
            interface.add(
                egui::Slider::new(&mut preferences.release_milliseconds, 0..=1000)
                    .text("Задержка закрытия, мс"),
            );
        });
    });
    interface.small(if push_to_talk {
        "При удержании клавиши порог не применяется."
    } else {
        "Уменьшите порог для тихого голоса; увеличьте, чтобы отсечь фон."
    });
    preferences.normalize();
    previous != *preferences
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_background_is_rejected_and_release_survives_short_pauses() {
        let preferences = VoiceActivation {
            enabled: true,
            threshold_decibels: -40,
            release_milliseconds: 40,
        };
        let mut gate = ActivationGate::default();
        let quiet = [32; 320];
        assert!(!gate.permits_packet(&quiet, preferences));
        let mut click = [0; 320];
        click[0] = 1000;
        assert!(!gate.permits_packet(&click, preferences));
        assert!(gate.permits_packet(&[3276; 320], preferences));
        assert!(gate.permits_packet(&quiet, preferences));
        assert!(gate.permits_packet(&quiet, preferences));
        assert!(!gate.permits_packet(&quiet, preferences));
        assert!(gate.permits_packet(&[3276; 320], preferences));
        gate.reset();
        assert!(!gate.permits_packet(&quiet, preferences));
        assert!(gate.permits_packet(&quiet, VoiceActivation::default()));
        assert!(!gate.permits_packet(&quiet, preferences));
    }

    #[test]
    fn configuration_roundtrip_bounds_corrupt_values() {
        let preferences = VoiceActivation {
            enabled: true,
            threshold_decibels: i16::MIN,
            release_milliseconds: u16::MAX,
        };
        let restored = VoiceActivation::decode(preferences.encode());
        assert_eq!(restored.threshold_decibels, -60);
        assert_eq!(restored.release_milliseconds, 1000);
        assert!(restored.enabled);
        let json = serde_json::to_string(&restored).unwrap();
        assert_eq!(
            serde_json::from_str::<VoiceActivation>(&json).unwrap(),
            restored
        );
        assert!(
            !serde_json::from_str::<VoiceActivation>("{}")
                .unwrap()
                .enabled
        );
    }
}
