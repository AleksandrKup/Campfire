//! RNNoise v0.2, 48 kHz mono frames, with aligned spectral strength control.
//!
//! Construct outside the audio callback, then move the owned processor into it.
//! Model weights are static. Processing and changing strength do not allocate.
//! Zero strength keeps RNNoise's high-pass/windowing/delay; use the caller's
//! direct bypass for bit-exact Off. See MODEL-LICENSE-STATUS.txt for model terms.
use std::{ffi::c_void, fmt, ptr::NonNull};

pub const SAMPLE_RATE: usize = 48_000;
pub const FRAME_SAMPLES: usize = 480;
pub const DELAY_SAMPLES: usize = 960;

unsafe extern "C" {
    fn rnnoise_get_frame_size() -> i32;
    fn rnnoise_create(model: *mut c_void) -> *mut c_void;
    fn rnnoise_destroy(state: *mut c_void);
    fn rnnoise_process_frame(state: *mut c_void, output: *mut f32, input: *const f32) -> f32;
    fn campfire_rnnoise_set_strength(state: *mut c_void, strength: f32);
    fn campfire_rnnoise_get_strength(state: *const c_void) -> f32;
    fn campfire_rnnoise_limit_arch(state: *mut c_void, maximum_arch: i32);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitializationError {
    UnexpectedFrameSize,
    AllocationOrModel,
}

impl fmt::Display for InitializationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::UnexpectedFrameSize => "RNNoise reported an unexpected frame size",
            Self::AllocationOrModel => "RNNoise could not allocate or initialize its model state",
        })
    }
}
impl std::error::Error for InitializationError {}

pub struct Denoiser {
    state: NonNull<c_void>,
}

// SAFETY: the C state is exclusively owned, stores no thread-affine resources,
// and references only immutable model/FFT tables. Processing requires &mut self.
// No Sync implementation: one state must not be used concurrently.
unsafe impl Send for Denoiser {}

impl Denoiser {
    pub fn new() -> Result<Self, InitializationError> {
        if unsafe { rnnoise_get_frame_size() } != FRAME_SAMPLES as i32 {
            return Err(InitializationError::UnexpectedFrameSize);
        }
        let state = NonNull::new(unsafe { rnnoise_create(std::ptr::null_mut()) })
            .ok_or(InitializationError::AllocationOrModel)?;
        // Upstream v0.2 CPUID dispatch omits the OS AVX-state check. Initialization
        // only selects an integer; lower it before the first SIMD inference call.
        let maximum_arch =
            if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
                2
            } else if std::is_x86_feature_detected!("sse4.1") {
                1
            } else {
                0
            };
        unsafe { campfire_rnnoise_limit_arch(state.as_ptr(), maximum_arch) };
        Ok(Self { state })
    }

    /// Sets 0..=1; finite out-of-range values are clamped, non-finite means zero.
    /// After processing starts, change is limited to 0.1 per 10 ms frame.
    /// Before the first frame the initial setting applies immediately.
    pub fn set_strength(&mut self, strength: f32) {
        let strength = if strength.is_finite() {
            strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        unsafe { campfire_rnnoise_set_strength(self.state.as_ptr(), strength) };
    }

    pub fn applied_strength(&self) -> f32 {
        unsafe { campfire_rnnoise_get_strength(self.state.as_ptr()) }
    }

    /// Normalized f32 input/output. Returns upstream's VAD probability without
    /// using it as a gate. Invalid input is silenced, and input is bounded to
    /// the documented PCM range before reaching C. Output is not gain-normalized.
    pub fn process(&mut self, frame: &mut [f32; FRAME_SAMPLES]) -> f32 {
        for sample in frame.iter_mut() {
            *sample = if sample.is_finite() {
                sample.clamp(-1.0, 1.0) * 32768.0
            } else {
                0.0
            };
        }
        let samples = frame.as_mut_ptr();
        // The upstream API explicitly supports identical input/output buffers.
        let probability = unsafe { rnnoise_process_frame(self.state.as_ptr(), samples, samples) };
        for sample in frame.iter_mut() {
            *sample /= 32768.0;
        }
        probability
    }
}

impl Drop for Denoiser {
    fn drop(&mut self) {
        unsafe { rnnoise_destroy(self.state.as_ptr()) };
    }
}

#[cfg(feature = "test-support")]
pub mod test_support;
