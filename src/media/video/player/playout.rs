use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

// One frame of lookahead at 60 Hz, with a little room for decoder jitter.
const LOOKAHEAD: Duration = Duration::from_millis(20);
const PAINT_TOLERANCE: Duration = Duration::from_millis(2);
const CLOCK_TOLERANCE: Duration = Duration::from_millis(80);
const MAX_FRAMES: usize = 4;

pub(super) struct Playout<T> {
    clock: Option<(u64, u64, Instant)>,
    frames: VecDeque<(Instant, T)>,
}

impl<T> Playout<T> {
    pub(super) fn new() -> Self {
        Self {
            clock: None,
            frames: VecDeque::new(),
        }
    }

    pub(super) fn push(
        &mut self,
        session: u64,
        timestamp_us: u64,
        now: Instant,
        frame: T,
    ) -> (usize, Option<Duration>) {
        let old_front = self.frames.front().map(|&(deadline, _)| deadline);
        // When the oldest frame in a full queue is only now due or still in the future,
        // evicting it would let a clock running ahead starve presentation.
        let clock_starves_queue =
            self.frames.len() == MAX_FRAMES && old_front.is_some_and(|deadline| deadline >= now);
        let mut skipped = 0;
        let deadline = self
            .clock
            .and_then(|(previous_session, previous_us, previous_deadline)| {
                let delta = timestamp_us.checked_sub(previous_us)?;
                if previous_session != session || delta == 0 {
                    return None;
                }
                previous_deadline.checked_add(Duration::from_micros(delta))
            })
            .filter(|deadline| {
                !clock_starves_queue
                    && deadline.saturating_duration_since(now) <= CLOCK_TOLERANCE
                    && now.saturating_duration_since(*deadline) <= CLOCK_TOLERANCE
            })
            .unwrap_or_else(|| {
                skipped = self.frames.len();
                self.frames.clear();
                if skipped == 0 { now + LOOKAHEAD } else { now }
            });
        self.clock = Some((session, timestamp_us, deadline));
        if self.frames.len() == MAX_FRAMES {
            self.frames.pop_front();
            skipped += 1;
        }
        self.frames.push_back((deadline, frame));
        let first = self.frames[0].0;
        (
            skipped,
            (old_front != Some(first)).then(|| first.saturating_duration_since(now)),
        )
    }

    pub(super) fn take_due(&mut self, now: Instant) -> (Option<T>, usize, Option<Duration>) {
        let mut due = self
            .frames
            .partition_point(|(deadline, _)| *deadline <= now);
        // A paint just before a deadline can be the only paint this refresh.
        // Only take an early frame if doing so wouldn't replace a due frame.
        if due == 0
            && self.frames.front().is_some_and(|(deadline, _)| {
                deadline.saturating_duration_since(now) <= PAINT_TOLERANCE
            })
        {
            due = 1;
        }
        let skipped = due.saturating_sub(1);
        let frame = if due > 0 {
            self.frames.drain(..skipped);
            self.frames.pop_front().map(|(_, frame)| frame)
        } else {
            None
        };
        let next = self
            .frames
            .front()
            .map(|(deadline, _)| deadline.saturating_duration_since(now));
        (frame, skipped, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paint_just_before_the_deadline_does_not_cause_two_frames_to_collide() {
        let start = Instant::now();
        let mut queue = Playout::new();
        queue.push(1, 0, start, 0);
        assert_eq!(
            queue
                .take_due(start + LOOKAHEAD - Duration::from_millis(3))
                .0,
            None
        );
        assert_eq!(
            queue
                .take_due(start + LOOKAHEAD - Duration::from_millis(1))
                .0,
            Some(0)
        );
        queue.push(1, 16_667, start + Duration::from_millis(16), 1);
        queue.push(1, 33_334, start + Duration::from_millis(33), 2);
        assert_eq!(
            queue.take_due(start + LOOKAHEAD + Duration::from_micros(33_334)),
            (Some(2), 1, None)
        );
    }

    #[test]
    fn bounded_bursts_keep_order_and_a_stalled_ui_catches_up() {
        let start = Instant::now();
        let mut queue = Playout::new();
        for index in 0..4 {
            assert_eq!(queue.push(5, index * 16_000, start, index).0, 0);
        }
        assert_eq!(queue.take_due(start), (None, 0, Some(LOOKAHEAD)));
        assert_eq!(queue.take_due(start + LOOKAHEAD).0, Some(0));
        for index in 4..=6 {
            let now = start + Duration::from_millis(index * 16);
            queue.push(5, index * 16_000, now, index);
        }
        assert_eq!(
            queue.take_due(start + Duration::from_secs(1)),
            (Some(6), 3, None)
        );
        assert!(queue.frames.is_empty());
    }

    #[test]
    fn discontinuities_and_repeated_timestamps_cannot_hold_a_frame_indefinitely() {
        let now = Instant::now();
        let mut queue = Playout::new();
        queue.push(3, u64::MAX, now, 1);
        assert_eq!(queue.push(4, 0, now, 2).0, 1);
        assert_eq!(queue.take_due(now).0, Some(2));
        queue.push(4, u64::MAX, now, 3);
        queue.push(4, u64::MAX, now, 4);
        assert_eq!(queue.take_due(now).0, Some(4));
    }

    #[test]
    fn a_forward_timestamp_jump_cannot_starve_the_display_queue() {
        for first_timestamp in [80_000, 70_668] {
            let start = Instant::now();
            let mut queue = Playout::new();
            queue.push(3, 0, start, 0);
            assert_eq!(queue.take_due(start + LOOKAHEAD).0, Some(0));

            let mut displayed = Vec::new();
            for index in 0..60 {
                let now = start + Duration::from_micros(24_000 + index * 16_667);
                queue.push(3, first_timestamp + index * 16_667, now, index + 1);
                displayed.extend(queue.take_due(now).0);
            }
            assert!(
                displayed.len() >= 55,
                "Only displayed {} frames after a jump of {first_timestamp} us",
                displayed.len()
            );
            assert!(displayed.windows(2).all(|frames| frames[0] < frames[1]));
        }
    }
}
