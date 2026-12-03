//! RNNoise v0.2 adapter for offline comparison; no audio devices or disk I/O.
use std::{ffi::c_void, fmt, ptr::NonNull};

pub const SAMPLE_RATE: usize = 48_000;
pub const FRAME_SAMPLES: usize = 480;
// One analysis/overlap-add hop plus one delayed spectrum in RNNoise v0.2.
// The benchmark should confirm this independently on clean speech.
pub const EXPECTED_DELAY_SAMPLES: usize = 960;

unsafe extern "C" {
    fn rnnoise_get_size() -> i32;
    fn rnnoise_get_frame_size() -> i32;
    fn rnnoise_create(model: *mut c_void) -> *mut c_void;
    fn rnnoise_destroy(state: *mut c_void);
    fn rnnoise_process_frame(state: *mut c_void, output: *mut f32, input: *const f32) -> f32;
    fn rnn_select_arch() -> i32;
}

#[derive(Debug)]
pub struct RnnoiseError(&'static str);

impl fmt::Display for RnnoiseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}
impl std::error::Error for RnnoiseError {}

pub struct Rnnoise {
    state: NonNull<c_void>,
}

impl Rnnoise {
    pub fn new() -> Result<Self, RnnoiseError> {
        // The linked source/model is fixed by the experiment manifest.
        if unsafe { rnnoise_get_frame_size() } != FRAME_SAMPLES as i32 {
            return Err(RnnoiseError("Unexpected RNNoise frame size"));
        }
        let state = NonNull::new(unsafe { rnnoise_create(std::ptr::null_mut()) }).ok_or(
            RnnoiseError("RNNoise could not initialize its default model"),
        )?;
        Ok(Self { state })
    }

    /// Input/output: normalized mono PCM at 48 kHz. No VAD gating or AGC.
    /// In-place processing is the same API usage as the upstream example.
    pub fn process(&mut self, frame: &mut [f32; FRAME_SAMPLES]) -> f32 {
        for sample in frame.iter_mut() {
            *sample *= 32768.0;
        }
        let samples = frame.as_mut_ptr();
        let vad = unsafe { rnnoise_process_frame(self.state.as_ptr(), samples, samples) };
        for sample in frame.iter_mut() {
            *sample /= 32768.0;
        }
        vad
    }

    pub fn state_bytes() -> usize {
        unsafe { rnnoise_get_size() as usize }
    }

    pub fn backend_name() -> &'static str {
        match unsafe { rnn_select_arch() } {
            0 => "SSE2 baseline",
            1 => "SSE4.1",
            2 => "AVX2/FMA",
            _ => "unknown",
        }
    }
}

impl Drop for Rnnoise {
    fn drop(&mut self) {
        unsafe { rnnoise_destroy(self.state.as_ptr()) };
    }
}
