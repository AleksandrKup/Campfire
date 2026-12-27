use crate::voice_codec::SAMPLE_RATE;
use std::f64::consts::PI;

const BASE_TAPS: usize = 32;
const MAX_TAPS: usize = BASE_TAPS * 3;
const PHASES: usize = 192;

/// A single table per output device. Its input is always mono decoded Opus.
pub(super) struct VoiceOutputRate {
    pub(super) hertz: u32,
    kernels: Option<Box<[f32]>>,
    taps: usize,
}

impl VoiceOutputRate {
    pub(super) fn new(hertz: u32) -> Self {
        // Keep the filter narrow enough to reject aliases even at low output rates.
        let taps = BASE_TAPS * (SAMPLE_RATE / 2).div_ceil(hertz).clamp(1, 3) as usize;
        let kernels = (hertz != SAMPLE_RATE).then(|| {
            let bandwidth = (f64::from(hertz) / f64::from(SAMPLE_RATE)).min(1.0);
            (0..=PHASES)
                .flat_map(|phase| {
                    let fraction = phase as f64 / PHASES as f64;
                    // Blackman-windowed sinc, delayed by half the filter length.
                    let mut weights = [0.0; MAX_TAPS];
                    for (tap, weight) in weights[..taps].iter_mut().enumerate() {
                        let half = (taps / 2) as f64;
                        let offset = tap as f64 + fraction - half;
                        let angle = PI * offset / half;
                        let window = 0.42 + 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos();
                        let sinc = if offset == 0.0 {
                            bandwidth
                        } else {
                            (PI * bandwidth * offset).sin() / (PI * offset)
                        };
                        *weight = sinc * window;
                    }
                    let sum: f64 = weights[..taps].iter().sum();
                    weights
                        .into_iter()
                        .take(taps)
                        .map(move |weight| (weight / sum) as f32)
                })
                .collect()
        });
        Self {
            hertz,
            kernels,
            taps,
        }
    }

    pub(super) fn sample(&self, history: &VoiceHistory, current: f32, phase: f64) -> f32 {
        let Some(kernels) = &self.kernels else {
            return current;
        };
        if history.active_taps == 0 {
            return 0.0;
        }
        let start = (phase * PHASES as f64).round() as usize * self.taps;
        let kernel = &kernels[start..start + self.taps];
        history.samples[history.newest..history.newest + self.taps]
            .iter()
            .zip(kernel)
            .map(|(sample, weight)| sample * weight)
            .sum()
    }
}

pub(super) struct VoiceHistory {
    // A mirrored ring makes the entire newest-to-oldest window contiguous.
    samples: [f32; MAX_TAPS * 2],
    newest: usize,
    active_taps: usize,
}

impl Default for VoiceHistory {
    fn default() -> Self {
        Self {
            samples: [0.0; MAX_TAPS * 2],
            newest: 0,
            active_taps: 0,
        }
    }
}

impl VoiceHistory {
    // A native-rate block needs no convolution, but keep its tail so that
    // switching to a different output device preserves the filter history.
    pub(super) fn push_tail(&mut self, samples: &[[f32; 2]]) {
        for sample in &samples[samples.len().saturating_sub(MAX_TAPS)..] {
            self.push(sample[0]);
        }
    }

    pub(super) fn push_silence(&mut self, frames: usize) {
        for _ in 0..frames.min(self.active_taps) {
            self.push(0.0);
        }
    }

    pub(super) fn push(&mut self, sample: f32) {
        if sample != 0.0 {
            self.active_taps = MAX_TAPS;
        } else if self.active_taps == 0 {
            return;
        } else {
            self.active_taps -= 1;
        }
        self.newest = (self.newest + MAX_TAPS - 1) % MAX_TAPS;
        self.samples[self.newest] = sample;
        self.samples[self.newest + MAX_TAPS] = sample;
    }
}

#[cfg(feature = "test-support")]
pub mod test_support {
    use super::*;

    pub fn low_rate_output_rejects_aliases_and_an_empty_history_is_silent() {
        let device = VoiceOutputRate::new(8000);
        let level = |hz: f64| {
            let mut history = VoiceHistory::default();
            let mut energy = 0.0;
            for index in 0..SAMPLE_RATE {
                let sample =
                    (2.0 * PI * hz * f64::from(index) / f64::from(SAMPLE_RATE)).sin() as f32;
                history.push(sample);
                if index >= SAMPLE_RATE / 2 && index % (SAMPLE_RATE / device.hertz) == 0 {
                    energy += device.sample(&history, sample, 0.0).powi(2);
                }
            }
            for _ in 0..MAX_TAPS {
                history.push(0.0);
            }
            assert_eq!(device.sample(&history, 0.0, 0.0), 0.0);
            (energy / (device.hertz as f32 / 2.0)).sqrt()
        };
        let speech = level(1000.0);
        let above_nyquist = level(6000.0);
        assert!((0.69..0.72).contains(&speech));
        assert!(above_nyquist < speech * 0.005);
    }
}
