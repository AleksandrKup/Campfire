use std::{
    sync::atomic::{AtomicU8, Ordering},
    time::{Duration, Instant},
};

/// Each native stream owns its own health token. A late callback from a
/// replaced stream cannot invalidate the new stream or enqueue more notices.
#[derive(Default)]
pub(super) struct DeviceHealth(AtomicU8);

impl DeviceHealth {
    pub(super) fn fail(&self) {
        let _ = self
            .0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire);
    }

    pub(super) fn failed(&self) -> bool {
        self.0.load(Ordering::Acquire) != 0
    }

    pub(super) fn take_notice(&self) -> bool {
        self.0
            .compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

#[derive(Default)]
pub(super) struct Retry {
    next: Option<Instant>,
    attempts: u32,
}

impl Retry {
    pub(super) fn due(&mut self, failed: bool, now: Instant) -> bool {
        if !failed {
            *self = Self::default();
            return false;
        }
        now >= *self.next.get_or_insert(now + Duration::from_millis(250))
    }

    pub(super) fn attempted(&mut self, recovered: bool, now: Instant) {
        if recovered {
            *self = Self::default();
        } else {
            self.attempts = self.attempts.saturating_add(1);
            self.next = Some(now + Duration::from_millis(250 << self.attempts.min(5)));
        }
    }
}

#[cfg(feature = "test-support")]
pub mod test_support {
    use super::*;

    pub fn failed_devices_retry_without_notice_flood_and_old_callbacks_are_isolated() {
        let broken = DeviceHealth::default();
        let mut retry = Retry::default();
        let now = Instant::now();
        broken.fail();
        for _ in 0..1000 {
            broken.fail();
        }
        assert!(broken.take_notice());
        assert!(!broken.take_notice());
        assert!(broken.failed());
        assert!(!retry.due(true, now));
        assert!(!retry.due(true, now + Duration::from_millis(249)));
        assert!(retry.due(true, now + Duration::from_millis(250)));
        retry.attempted(false, now + Duration::from_millis(250));
        assert!(!retry.due(true, now + Duration::from_millis(749)));
        assert!(retry.due(true, now + Duration::from_millis(750)));
        let replacement = DeviceHealth::default();
        retry.attempted(true, now + Duration::from_millis(750));
        broken.fail();
        assert!(!replacement.failed());
        assert!(!retry.due(replacement.failed(), now + Duration::from_secs(60)));
        replacement.fail();
        assert!(replacement.take_notice());
        assert!(!retry.due(true, now + Duration::from_secs(60)));
        assert!(retry.due(true, now + Duration::from_millis(60250)));
        retry.attempted(false, now + Duration::from_millis(60250));
        assert!(!retry.due(false, now + Duration::from_secs(61)));
        // Muting/cancelling recovery resets the retry schedule.
        assert!(!retry.due(true, now + Duration::from_secs(90)));
    }
}
