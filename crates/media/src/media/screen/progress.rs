use campfire_application::screen_share::{CaptureError, CaptureFailure};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

// Track native encoding work rather than packet age: a minimized source can
// legitimately produce no frames, but a single encoder call cannot run forever.
const ENCODER_OPERATION_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct EncoderProgress {
    started: Mutex<Option<Instant>>,
}

impl EncoderProgress {
    pub(super) fn begin(self: &Arc<Self>) -> EncodingOperation {
        self.begin_at(Instant::now())
    }

    fn begin_at(self: &Arc<Self>, now: Instant) -> EncodingOperation {
        *self.started.lock().unwrap() = Some(now);
        EncodingOperation(self.clone())
    }

    pub(super) fn check(&self, now: Instant) -> Result<(), CaptureError> {
        if self.started.lock().unwrap().is_some_and(|started| {
            now.saturating_duration_since(started) >= ENCODER_OPERATION_TIMEOUT
        }) {
            return Err(CaptureError {
                cause: CaptureFailure::Encoder,
                detail:
                    "Кодировщик перестал отвечать. Трансляция остановлена, её можно запустить снова"
                        .into(),
            });
        }
        Ok(())
    }
}

pub(super) struct EncodingOperation(Arc<EncoderProgress>);
impl Drop for EncodingOperation {
    fn drop(&mut self) {
        *self.0.started.lock().unwrap() = None;
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub fn encoding_stall_expires_despite_empty_replies_but_idle_sources_do_not() {
        let progress = Arc::new(EncoderProgress::default());
        let now = Instant::now();
        // Static/minimized input is not inside an encoding operation.
        assert!(progress.check(now + Duration::from_secs(3600)).is_ok());
        let encoding = progress.begin_at(now);
        for reply in 1..250 {
            // Every response can still be a successful empty 40 ms poll.
            assert!(
                progress
                    .check(now + Duration::from_millis(reply * 40))
                    .is_ok()
            );
        }
        let failure = progress.check(now + ENCODER_OPERATION_TIMEOUT).unwrap_err();
        assert_eq!(failure.cause, CaptureFailure::Encoder);
        drop(encoding);
        assert!(progress.check(now + Duration::from_secs(3600)).is_ok());
        // Successful frames reset only the native operation, not a forever-
        // extending heartbeat from the IPC responder.
        for frame in 0..120 {
            let start = now + Duration::from_millis(frame * 20);
            let encoding = progress.begin_at(start);
            assert!(progress.check(start + Duration::from_millis(12)).is_ok());
            drop(encoding);
        }
    }
}
