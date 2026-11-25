/// Linked peak protection: fast attenuation and a 150 ms release avoid repeated
/// hard clipping without allocating, buffering, or adding playback latency.
pub(super) struct PeakLimiter {
    gain: f32,
    release: f32,
}

impl PeakLimiter {
    pub(super) fn new(sample_rate: u32) -> Self {
        Self {
            gain: 1.0,
            release: 1.0 - (-1.0 / (0.15 * sample_rate.max(1) as f32)).exp(),
        }
    }

    pub(super) fn reset(&mut self) {
        self.gain = 1.0;
    }

    pub(super) fn mono(&mut self, sample: f32) -> f32 {
        self.stereo([sample; 2])[0]
    }

    pub(super) fn stereo(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let frame = frame.map(|sample| if sample.is_finite() { sample } else { 0.0 });
        let peak = frame[0].abs().max(frame[1].abs());
        let target = if peak > 0.98 { 0.98 / peak } else { 1.0 };
        if target < self.gain {
            self.gain = target;
        } else {
            self.gain += (target - self.gain) * self.release;
        }
        frame.map(|sample| sample * self.gain)
    }
}

impl Default for PeakLimiter {
    fn default() -> Self {
        Self::new(crate::voice_codec::SAMPLE_RATE)
    }
}

#[cfg(feature = "test-support")]
pub mod test_support {
    use super::*;

    fn amplitude(samples: &[f32], frequency: f64, sample_rate: u32) -> f64 {
        let (real, imaginary) =
            samples
                .iter()
                .enumerate()
                .fold((0.0, 0.0), |sum, (index, &value)| {
                    let phase =
                        std::f64::consts::TAU * frequency * index as f64 / f64::from(sample_rate);
                    (
                        sum.0 + f64::from(value) * phase.cos(),
                        sum.1 + f64::from(value) * phase.sin(),
                    )
                });
        2.0 * real.hypot(imaginary) / samples.len() as f64
    }

    pub fn overload_keeps_the_waveform_instead_of_flattening_each_peak() {
        for rate in [16_000, 48_000] {
            let input = (0..rate)
                .map(|index| {
                    (std::f64::consts::TAU * 1000.0 * f64::from(index) / f64::from(rate)).sin()
                        as f32
                        * 1.8
                })
                .collect::<Vec<_>>();
            let mut limiter = PeakLimiter::new(rate);
            let protected = input
                .iter()
                .map(|&sample| limiter.mono(sample))
                .collect::<Vec<_>>();
            assert!(protected.iter().all(|sample| sample.abs() <= 0.980_001));
            let clipped = input
                .iter()
                .map(|sample| sample.clamp(-1.0, 1.0))
                .collect::<Vec<_>>();
            let protected = &protected[rate as usize / 2..];
            let clipped = &clipped[rate as usize / 2..];
            let protected_distortion =
                amplitude(protected, 3000.0, rate) / amplitude(protected, 1000.0, rate);
            let clipped_distortion =
                amplitude(clipped, 3000.0, rate) / amplitude(clipped, 1000.0, rate);
            assert!(amplitude(protected, 1000.0, rate) > 0.9);
            assert!(protected_distortion < 0.01);
            assert!(protected_distortion * 5.0 < clipped_distortion);
        }
    }

    pub fn quiet_gain_is_preserved_stereo_stays_linked_and_silence_recovers() {
        let mut limiter = PeakLimiter::new(48_000);
        assert_eq!(limiter.stereo([0.2, -0.1]), [0.2, -0.1]);
        let limited = limiter.stereo([1.8, 0.9]);
        assert!((limited[0] / limited[1] - 2.0).abs() < 0.0001);
        for _ in 0..48_000 {
            limiter.stereo([0.0; 2]);
        }
        assert!((limiter.mono(0.2) - 0.2).abs() < 0.001);
        limiter.reset();
        assert_eq!(limiter.mono(0.2), 0.2);
        assert!(
            limiter
                .stereo([f32::NAN, f32::INFINITY])
                .iter()
                .all(|sample| *sample == 0.0)
        );
    }
}
