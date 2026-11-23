use crate::media::voice_codec::SAMPLE_RATE;
use std::f64::consts::PI;

const TAPS: usize = 32;
const PHASES: usize = 192;

/// A single table per output device. Its input is always mono decoded Opus.
pub(super) struct VoiceOutputRate {
    pub(super) hertz: u32,
    kernels: Option<Box<[[f32; TAPS]]>>,
}

impl VoiceOutputRate {
    pub(super) fn new(hertz: u32) -> Self {
        let kernels = (hertz != SAMPLE_RATE).then(|| {
            let bandwidth = (f64::from(hertz) / f64::from(SAMPLE_RATE)).min(1.0);
            (0..=PHASES)
                .map(|phase| {
                    let fraction = phase as f64 / PHASES as f64;
                    // Blackman-windowed sinc, delayed by 16 input samples (1 ms).
                    // A lower output rate also needs an anti-aliasing low-pass.
                    let taps: [f64; TAPS] = std::array::from_fn(|tap| {
                        let offset = tap as f64 + fraction - (TAPS / 2) as f64;
                        let angle = PI * offset / (TAPS / 2) as f64;
                        let window = 0.42 + 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos();
                        let sinc = if offset == 0.0 {
                            bandwidth
                        } else {
                            (PI * bandwidth * offset).sin() / (PI * offset)
                        };
                        sinc * window
                    });
                    let sum: f64 = taps.iter().sum();
                    taps.map(|weight| (weight / sum) as f32)
                })
                .collect()
        });
        Self { hertz, kernels }
    }

    pub(super) fn sample(&self, history: &VoiceHistory, current: f32, phase: f64) -> f32 {
        let Some(kernels) = &self.kernels else {
            return current;
        };
        if history.active_taps == 0 {
            return 0.0;
        }
        let kernel = &kernels[(phase * PHASES as f64).round() as usize];
        history.samples[history.newest..history.newest + TAPS]
            .iter()
            .zip(kernel)
            .map(|(sample, weight)| sample * weight)
            .sum()
    }
}

pub(super) struct VoiceHistory {
    // A mirrored ring makes the entire newest-to-oldest window contiguous.
    samples: [f32; TAPS * 2],
    newest: usize,
    active_taps: usize,
}

impl Default for VoiceHistory {
    fn default() -> Self {
        Self {
            samples: [0.0; TAPS * 2],
            newest: 0,
            active_taps: 0,
        }
    }
}

impl VoiceHistory {
    pub(super) fn push(&mut self, sample: f32) {
        if sample != 0.0 {
            self.active_taps = TAPS;
        } else if self.active_taps == 0 {
            return;
        } else {
            self.active_taps -= 1;
        }
        self.newest = (self.newest + TAPS - 1) % TAPS;
        self.samples[self.newest] = sample;
        self.samples[self.newest + TAPS] = sample;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_rate_output_rejects_aliases_and_an_empty_history_is_silent() {
        let device = VoiceOutputRate::new(8000);
        let level = |hz: f64| {
            let mut history = VoiceHistory::default();
            let mut energy = 0.0;
            for index in 0..SAMPLE_RATE {
                let sample =
                    (2.0 * PI * hz * f64::from(index) / f64::from(SAMPLE_RATE)).sin() as f32;
                history.push(sample);
                if index >= SAMPLE_RATE / 2 && index % 2 == 1 {
                    energy += device.sample(&history, sample, 0.0).powi(2);
                }
            }
            for _ in 0..TAPS {
                history.push(0.0);
            }
            assert_eq!(device.sample(&history, 0.0, 0.0), 0.0);
            (energy / 4000.0).sqrt()
        };
        let speech = level(1000.0);
        let above_nyquist = level(6000.0);
        assert!((0.69..0.72).contains(&speech));
        assert!(above_nyquist < speech * 0.005);
    }
}
