use campfire_application::session::{EventSignal, NextEvent};
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

#[derive(Default)]
pub(crate) struct WorkspaceEventSignal {
    signaled: AtomicBool,
    permit: Notify,
}

impl WorkspaceEventSignal {
    pub(crate) fn event_queued(&self) {
        if !self.signaled.swap(true, Ordering::AcqRel) {
            self.permit.notify_one();
        }
    }
}

impl EventSignal for WorkspaceEventSignal {
    fn next(&self) -> NextEvent<'_> {
        Box::pin(self.permit.notified())
    }

    fn begin_drain(&self) {
        self.signaled.store(false, Ordering::Release);
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    use super::*;
    use std::task::{Context, Waker};

    pub fn wake_is_retained_and_coalesced_until_the_window_drains_events() {
        let signal = WorkspaceEventSignal::default();
        let mut context = Context::from_waker(Waker::noop());
        signal.event_queued();
        signal.event_queued();
        assert!(signal.next().as_mut().poll(&mut context).is_ready());

        let mut waiting = signal.next();
        signal.event_queued();
        assert!(waiting.as_mut().poll(&mut context).is_pending());

        signal.begin_drain();
        signal.event_queued();
        assert!(waiting.as_mut().poll(&mut context).is_ready());
    }
}
