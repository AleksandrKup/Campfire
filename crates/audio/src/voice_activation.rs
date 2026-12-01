pub(crate) use campfire_application::voice::settings::VoiceActivation;

#[derive(Default)]
pub(crate) struct ActivationGate {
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

#[cfg(feature = "test-support")]
pub mod test_support {
    use super::*;

    pub fn quiet_background_is_rejected_and_release_survives_short_pauses() {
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

    pub fn configuration_roundtrip_bounds_corrupt_values() {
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
