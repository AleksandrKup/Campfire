//! Screen capture, H.264 encode and decode, and isolated media workers.

mod media;

#[cfg(windows)]
pub use media::codec_process::NativePicture;
pub use media::codec_process::{WORKER_ARGUMENT, serve};
pub use media::share_session::EncoderPool;
pub use media::{screen, video};

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
