use crate::media::voice_codec::{FRAME_SAMPLES, SAMPLE_RATE};

const SAMPLES_PER_MS: usize = SAMPLE_RATE as usize / 1_000;
const OVERLAP: usize = 4 * SAMPLES_PER_MS;
const MIN_SKIP: usize = 2 * SAMPLES_PER_MS;
const MAX_SKIP: usize = 12 * SAMPLES_PER_MS;
const SPLICE: usize = 2 * SAMPLES_PER_MS;

#[derive(Default)]
pub(super) struct Compaction {
    budget: usize,
}

impl Compaction {
    pub(super) fn apply(&mut self, samples: &mut [f32; FRAME_SAMPLES], enabled: bool) -> usize {
        if !enabled {
            self.budget = 0;
            return samples.len();
        }
        // Accrue a 5% catch-up budget. Splice matching waveform segments at
        // the original sample rate so a voiced packet retains its pitch.
        self.budget = (self.budget + SAMPLES_PER_MS).min(MAX_SKIP);
        if self.budget < MIN_SKIP {
            return samples.len();
        }
        let reference = &samples[SPLICE..SPLICE + OVERLAP];
        let reference_energy: f32 = reference
            .iter()
            .step_by(4)
            .map(|sample| sample * sample)
            .sum();
        let mut best = (0.85, 0);
        if reference_energy > 0.000_001 {
            let score_at = |skip| {
                let candidate = &samples[SPLICE + skip..SPLICE + skip + OVERLAP];
                let (mut energy, mut dot) = (0.0, 0.0);
                for (&first, &second) in reference.iter().zip(candidate).step_by(4) {
                    energy += second * second;
                    dot += first * second;
                }
                dot / (reference_energy * energy).sqrt().max(0.000_001)
            };
            let mut before = score_at(MIN_SKIP - 1);
            let mut current = score_at(MIN_SKIP);
            for skip in MIN_SKIP..=self.budget {
                let after = score_at(skip + 1);
                if current > best.0 && current >= before && current > after {
                    best = (current, skip);
                }
                before = current;
                current = after;
            }
        }
        let skip = match best.1 {
            0 if reference_energy <= 0.000_001 || self.budget == MAX_SKIP => MIN_SKIP,
            0 => return samples.len(),
            skip => skip,
        };
        for index in 0..OVERLAP {
            let position = index + SPLICE;
            let blend = (index + 1) as f32 / OVERLAP as f32;
            samples[position] += (samples[position + skip] - samples[position]) * blend;
        }
        samples.copy_within(SPLICE + skip + OVERLAP.., SPLICE + OVERLAP);
        self.budget -= skip;
        samples.len() - skip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_and_high_tones_catch_up_without_changing_pitch() {
        for period in [480, 160] {
            let mut compaction = Compaction::default();
            let mut advanced = 0;
            let mut previous = 0.0;
            for frame in 0..120 {
                let mut samples = std::array::from_fn(|index| {
                    (std::f32::consts::TAU * ((frame * FRAME_SAMPLES + index) % period) as f32
                        / period as f32)
                        .sin()
                });
                let length = compaction.apply(&mut samples, true);
                advanced += FRAME_SAMPLES - length;
                for (index, &sample) in samples[..length].iter().enumerate() {
                    let elapsed = (frame + 1) * FRAME_SAMPLES - advanced - length + index;
                    let expected =
                        (std::f32::consts::TAU * (elapsed % period) as f32 / period as f32).sin();
                    assert!((sample - expected).abs() < 0.001);
                    assert!((sample - previous).abs() < 0.06);
                    previous = sample;
                }
            }
            assert!(advanced >= 5_000);
        }
    }
}
