//! Bounded stereo notifications generated at the playback sample rate.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivitySound {
    Joined,
    Left,
}

pub(super) fn activity_samples(kind: ActivitySound) -> Vec<[f32; 2]> {
    let (first, second) = match kind {
        ActivitySound::Joined => (660.0, 880.0),
        ActivitySound::Left => (880.0, 660.0),
    };
    (0..8640)
        .map(|sample_index| {
            let elapsed = sample_index as f32 / 48_000.0;
            let (time, frequency) = if elapsed < 0.07 {
                (elapsed, first)
            } else {
                (elapsed - 0.10, second)
            };
            let value = if (0.0..0.07).contains(&time) {
                let envelope = (time / 0.005).min((0.07 - time) / 0.005).clamp(0.0, 1.0);
                (time * frequency * std::f32::consts::TAU).sin() * 0.035 * envelope
            } else {
                0.0
            };
            [value; 2]
        })
        .collect()
}

pub(super) fn ringtone_samples() -> Vec<[f32; 2]> {
    const NOTES: [(f32, f32); 4] = [(0.0, 587.33), (0.18, 739.99), (0.37, 880.0), (0.67, 659.25)];
    const NOTE_DURATION: f32 = 0.65;
    (0..67_200)
        .map(|sample_index| {
            let elapsed_seconds = sample_index as f32 / 48_000.0;
            let value = NOTES
                .iter()
                .filter_map(|&(start, pitch)| {
                    let age = elapsed_seconds - start;
                    if !(0.0..NOTE_DURATION).contains(&age) {
                        return None;
                    }
                    let attack = (age / 0.012).min(1.0);
                    let release = ((NOTE_DURATION - age) / 0.12).min(1.0);
                    let phase = age * pitch * std::f32::consts::TAU;
                    let fundamental = phase.sin() * (-6.5 * age).exp();
                    let harmonics = (0.22 * (2.0 * phase).sin() + 0.09 * (2.76 * phase).sin())
                        * (-12.0 * age).exp();
                    Some(0.105 * attack * release * (fundamental + harmonics))
                })
                .sum();
            [value; 2]
        })
        .collect()
}

#[cfg(feature = "test-support")]
pub mod test_support {
    use super::*;

    pub fn ringtone_starts_and_ends_silently_at_bounded_volume() {
        let samples = ringtone_samples();
        assert_eq!(samples.first(), Some(&[0.0; 2]));
        assert_eq!(samples.last(), Some(&[0.0; 2]));
        assert!(samples.iter().all(|sample| sample[0].abs() <= 0.2));
        assert!(samples.iter().any(|sample| sample[0].abs() > 0.08));
    }

    pub fn activity_waveforms_are_bounded_and_audible() {
        for sound in [ActivitySound::Joined, ActivitySound::Left] {
            let samples = activity_samples(sound);
            assert_eq!(samples.len(), 8640);
            assert!(
                samples
                    .iter()
                    .all(|frame| frame[0].is_finite() && frame[0].abs() <= 0.035)
            );
            assert!(samples.iter().any(|frame| frame[0].abs() > 0.01));
        }
    }
}
