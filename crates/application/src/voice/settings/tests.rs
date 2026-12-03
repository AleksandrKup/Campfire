use super::*;
use serde_json::json;

#[test]
fn legacy_noise_levels_migrate_to_explicit_algorithm_and_strength() {
    for (legacy, enabled, strength) in [
        ("off", false, 100),
        ("low", true, 33),
        ("moderate", true, 67),
        ("high", true, 100),
    ] {
        let settings: NoiseSuppression = serde_json::from_value(json!(legacy)).unwrap();
        assert_eq!(settings.enabled, enabled);
        assert_eq!(settings.algorithm, NoiseSuppressionAlgorithm::WebRtc);
        assert_eq!(settings.strength_percent, strength);
        assert_eq!(
            serde_json::to_value(settings).unwrap(),
            json!({"enabled": enabled, "algorithm": "web_rtc", "strength_percent": strength})
        );
    }
    assert!(serde_json::from_value::<NoiseSuppression>(json!("unknown")).is_err());
}

#[test]
fn disabled_noise_preserves_the_algorithm_and_strength_in_the_profile() {
    let settings = NoiseSuppression {
        enabled: false,
        algorithm: NoiseSuppressionAlgorithm::DeepFilterNet,
        strength_percent: 74,
    };
    let stored = serde_json::to_value(settings).unwrap();
    assert_eq!(stored["algorithm"], "deep_filter_net");
    assert_eq!(
        serde_json::from_value::<NoiseSuppression>(stored).unwrap(),
        settings
    );
    assert!(!settings.is_active());
    assert!(
        NoiseSuppression {
            enabled: true,
            strength_percent: 0,
            ..settings
        }
        .is_active()
    );
    assert!(
        NoiseSuppression {
            enabled: true,
            ..settings
        }
        .is_active()
    );
}

#[test]
fn noise_preferences_default_and_bound_strength_without_enabling_the_effect() {
    let defaults: NoiseSuppression = serde_json::from_value(json!({})).unwrap();
    assert_eq!(defaults, NoiseSuppression::default());
    let excessive: NoiseSuppression = serde_json::from_value(json!({
        "enabled": false, "algorithm": "rn_noise", "strength_percent": 255,
    }))
    .unwrap();
    assert!(!excessive.enabled);
    assert_eq!(excessive.algorithm, NoiseSuppressionAlgorithm::RnNoise);
    assert_eq!(excessive.strength_percent, 100);
}

#[test]
fn capture_effects_atomic_roundtrip_keeps_all_algorithms_strengths_and_flags_separate() {
    for algorithm in [
        NoiseSuppressionAlgorithm::WebRtc,
        NoiseSuppressionAlgorithm::RnNoise,
        NoiseSuppressionAlgorithm::DeepFilterNet,
    ] {
        for strength_percent in 0..=100 {
            for enabled in [false, true] {
                for automatic_gain in [false, true] {
                    let effects = CaptureEffects {
                        noise_suppression: NoiseSuppression {
                            enabled,
                            algorithm,
                            strength_percent,
                        },
                        automatic_gain,
                    };
                    let encoded = effects.encode();
                    assert_eq!(effects.noise_suppression.is_active(), enabled);
                    assert_eq!(CaptureEffects::decode(encoded), effects);
                    assert_eq!(encoded & 1 != 0, enabled);
                    assert_eq!(encoded >> 31 != 0, automatic_gain);
                    assert_eq!((encoded >> 8) & 0x7f, u32::from(strength_percent));
                }
            }
        }
    }
    let corrupt = CaptureEffects::decode(u32::MAX);
    assert_eq!(
        corrupt.noise_suppression.algorithm,
        NoiseSuppressionAlgorithm::WebRtc
    );
    assert_eq!(corrupt.noise_suppression.strength_percent, 100);
    assert!(corrupt.noise_suppression.enabled && corrupt.automatic_gain);
}
