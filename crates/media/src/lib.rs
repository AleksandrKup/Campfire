//! Screen capture, H.264 encode and decode, and isolated media workers.

mod media;

#[cfg(windows)]
pub use media::codec_process::NativePicture;
use media::codec_process::WORKER_ARGUMENT;
pub use media::codec_process::serve;
pub use media::share_session::EncoderPool;
pub use media::{screen, video};

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;

/// Recognizes the private codec worker before normal GUI startup.
pub fn is_worker() -> bool {
    std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == WORKER_ARGUMENT)
}
