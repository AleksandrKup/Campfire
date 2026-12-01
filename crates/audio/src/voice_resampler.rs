use crate::voice_codec::SAMPLE_RATE;

/// Converts mono device samples to the Opus/AEC rate, keeping phase across callbacks.
pub(super) struct VoiceResampler {
    source_rate: u32,
    phase: u64,
    previous: f32,
    lowpass: Option<[LowpassSection; 4]>,
}

impl VoiceResampler {
    pub(super) fn new(source_rate: u32) -> Self {
        assert!(source_rate > 0);
        let lowpass = (source_rate > SAMPLE_RATE).then(|| {
            // Attenuate frequencies above the voice Nyquist limit before
            // downsampling so they cannot fold back into the voice band.
            let cutoff = 0.425 * f64::from(SAMPLE_RATE);
            let k = (std::f64::consts::PI * cutoff / f64::from(source_rate)).tan();
            std::array::from_fn(|index| {
                let pole_angle = (2 * index + 1) as f64 * std::f64::consts::PI / 16.0;
                let damping = 2.0 * pole_angle.cos() * k;
                let norm = 1.0 / (1.0 + damping + k * k);
                LowpassSection {
                    feed: k * k * norm,
                    feedback1: 2.0 * (k * k - 1.0) * norm,
                    feedback2: (1.0 - damping + k * k) * norm,
                    delay: [0.0; 2],
                }
            })
        });
        Self {
            source_rate,
            phase: 0,
            previous: 0.0,
            lowpass,
        }
    }

    pub(super) fn reset(&mut self) {
        self.phase = 0;
        self.previous = 0.0;
        if let Some(sections) = &mut self.lowpass {
            for section in sections {
                section.delay = [0.0; 2];
            }
        }
    }

    pub(super) fn push(&mut self, input: f32) -> impl Iterator<Item = f32> + use<> {
        let filtered = if let Some(sections) = &mut self.lowpass {
            sections
                .iter_mut()
                .fold(f64::from(input), |sample, section| section.filter(sample)) as f32
        } else {
            input
        };
        let previous = std::mem::replace(&mut self.previous, filtered);
        let source_rate = u64::from(self.source_rate);
        let target_rate = u64::from(SAMPLE_RATE);
        let accumulated = self.phase + target_rate;
        self.phase = accumulated % source_rate;
        (1..=accumulated / source_rate).map(move |step| {
            // Remaining fraction of the input interval after the output instant.
            let remaining = (accumulated - step * source_rate) as f32 / target_rate as f32;
            filtered + remaining * (previous - filtered)
        })
    }
}

struct LowpassSection {
    feed: f64,
    feedback1: f64,
    feedback2: f64,
    delay: [f64; 2],
}

impl LowpassSection {
    fn filter(&mut self, input: f64) -> f64 {
        // Flush the inaudible filter tail during digital silence.
        if input == 0.0 && self.delay[0].abs() + self.delay[1].abs() < 1e-20 {
            self.delay = [0.0; 2];
            return 0.0;
        }
        let feed = self.feed * input;
        let output = feed + self.delay[0];
        self.delay[0] = 2.0 * feed - self.feedback1 * output + self.delay[1];
        self.delay[1] = feed - self.feedback2 * output;
        output
    }
}

#[cfg(feature = "test-support")]
pub mod test_support {
    use super::*;

    pub fn exact_duration_and_reset_across_device_rates() {
        for rate in [8000, 11025, 16000, 22050, 44100, 48000, 96000, 192000] {
            let mut sampler = VoiceResampler::new(rate);
            let count: usize = (0..rate).map(|_| sampler.push(0.5).count()).sum();
            assert_eq!(count, SAMPLE_RATE as usize, "{rate}");
            sampler.reset();
            assert!(
                (0..rate / 100)
                    .flat_map(|_| sampler.push(0.0))
                    .all(|sample| sample == 0.0)
            );
        }
    }
}
