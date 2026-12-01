//! Push-to-talk release timing on the active voice route.
use crate::profile::preferences::TalkShortcut;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct TalkGate {
    previous: Option<(TalkShortcut, Instant)>,
}

impl TalkGate {
    pub fn permits(&mut self, binding: TalkShortcut, pressed: bool, now: Instant) -> bool {
        if self.previous.is_some_and(|(old, _)| old != binding) {
            self.reset();
        }
        if pressed {
            self.previous = Some((binding, now));
            true
        } else {
            self.previous.is_some_and(|(old, last_press)| {
                binding == old
                    && now.saturating_duration_since(last_press)
                        < Duration::from_millis(u64::from(binding.release_delay_milliseconds))
            })
        }
    }

    pub fn reset(&mut self) {
        self.previous = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_delay_is_scoped_to_the_enabled_binding_and_route() {
        let mut gate = TalkGate::default();
        let binding = TalkShortcut {
            release_delay_milliseconds: 150,
            ..Default::default()
        };
        let now = Instant::now();
        assert!(!gate.permits(binding, false, now));
        assert!(gate.permits(binding, true, now));
        assert!(gate.permits(binding, false, now + Duration::from_millis(149)));
        assert!(!gate.permits(binding, false, now + Duration::from_millis(150)));
        assert!(!gate.permits(TalkShortcut::default(), false, now));
        gate.reset();
        assert!(!gate.permits(binding, false, now));
    }
}
