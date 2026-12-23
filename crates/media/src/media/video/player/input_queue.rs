use bytes::Bytes;
use std::{
    collections::VecDeque,
    sync::{
        Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::RecvTimeoutError,
    },
    time::{Duration, Instant},
};

pub(super) const CAPACITY: usize = 16;
// A cold hardware decoder can take longer than the 16-packet input queue
// covers at 60 Hz. Keep at most one half-second GOP of *compressed* video
// while the first keyframe is in the decoder. Never wait for this to fill.
const STARTUP_FRAMES: usize = 30;
const STARTUP_BYTES: usize = 4 * 1024 * 1024;
const STARTUP_WINDOW: Duration = Duration::from_millis(500);

pub(super) struct QueuedFrame {
    pub(super) bytes: Bytes,
    pub(super) arrival: Instant,
    pub(super) keyframe: bool,
}

#[derive(Default)]
pub(super) struct InputQueue {
    state: Mutex<QueueState>,
    ready: Condvar,
    decoder_needs_keyframe: AtomicBool,
}

#[derive(Default)]
struct QueueState {
    frames: VecDeque<QueuedFrame>,
    startup: Option<Instant>,
    dropped_tail: bool,
    closed: bool,
}

impl QueueState {
    fn can_hold_during_startup(&self, frame: &QueuedFrame) -> bool {
        !frame.keyframe
            && self.frames.len() < STARTUP_FRAMES
            && self.startup.is_some_and(|start| {
                frame.arrival.saturating_duration_since(start) < STARTUP_WINDOW
            })
            && self
                .frames
                .iter()
                .map(|queued| queued.bytes.len())
                .sum::<usize>()
                + frame.bytes.len()
                <= STARTUP_BYTES
    }
}

impl InputQueue {
    pub(super) fn starting_decoder(&self, arrival: Instant) {
        self.state.lock().unwrap().startup = Some(arrival);
    }

    pub(super) fn set_decoder_needs_keyframe(&self, needed: bool) {
        self.decoder_needs_keyframe.store(needed, Ordering::Release);
    }

    pub(super) fn decoder_needs_keyframe(&self) -> bool {
        self.decoder_needs_keyframe.load(Ordering::Acquire)
    }

    pub(super) fn submit(&self, frame: QueuedFrame) -> (usize, bool) {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return (0, false);
        }
        let mut skipped = 0;
        if state.dropped_tail
            || (state.frames.len() >= CAPACITY && !state.can_hold_during_startup(&frame))
        {
            state.startup = None;
            let keep_from = if frame.keyframe {
                state.frames.len()
            } else if !state.dropped_tail
                && let Some(index) = state.frames.iter().rposition(|queued| queued.keyframe)
                && index > 0
            {
                index
            } else {
                // A dropped dependent frame breaks this part of the GOP.
                // Keep the decodable prefix until another keyframe arrives.
                state.dropped_tail = true;
                return (1, true);
            };
            skipped = keep_from;
            state.frames.drain(..keep_from);
            state.dropped_tail = false;
        }
        state.frames.push_back(frame);
        self.ready.notify_one();
        (skipped, false)
    }

    pub(super) fn recv(&self, timeout: Option<Duration>) -> Result<QueuedFrame, RecvTimeoutError> {
        let state = self.state.lock().unwrap();
        let is_empty = |state: &mut QueueState| !state.closed && state.frames.is_empty();
        let mut state = if let Some(timeout) = timeout {
            self.ready
                .wait_timeout_while(state, timeout, is_empty)
                .unwrap()
                .0
        } else {
            self.ready.wait_while(state, is_empty).unwrap()
        };
        let next = state.frames.pop_front();
        if state.frames.len() < CAPACITY {
            // The decoder has caught up. Later stalls use normal live recovery.
            state.startup = None;
        }
        next.ok_or(if state.closed {
            RecvTimeoutError::Disconnected
        } else {
            RecvTimeoutError::Timeout
        })
    }

    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.frames.clear();
        self.ready.notify_one();
    }
}
