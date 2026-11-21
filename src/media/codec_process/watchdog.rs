use super::process::Control;
use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct RequestState {
    deadline: Option<Instant>,
    closed: bool,
}

/// Killing the job releases both pipe directions, including a write blocked on a stalled driver.
pub(super) struct Watchdog {
    state: Arc<(Mutex<RequestState>, Condvar)>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Watchdog {
    pub(super) fn start(control: Control) -> Self {
        let state = Arc::new((Mutex::new(RequestState::default()), Condvar::new()));
        let monitor = Arc::clone(&state);
        let thread = thread::spawn(move || {
            let (lock, changed) = &*monitor;
            let mut state = lock.lock().unwrap();
            while !state.closed {
                if let Some(deadline) = state.deadline {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        drop(state);
                        control.retire();
                        return;
                    }
                    state = changed.wait_timeout(state, remaining).unwrap().0;
                } else {
                    state = changed.wait(state).unwrap();
                }
            }
        });
        Self {
            state,
            thread: Some(thread),
        }
    }
    pub(super) fn active(&self, active: bool) {
        self.state.0.lock().unwrap().deadline =
            active.then(|| Instant::now() + Duration::from_secs(30));
        self.state.1.notify_one();
    }
}
impl Drop for Watchdog {
    fn drop(&mut self) {
        self.state.0.lock().unwrap().closed = true;
        self.state.1.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
