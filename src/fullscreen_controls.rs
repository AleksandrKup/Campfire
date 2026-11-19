use std::time::{Duration, Instant};

/// Visibility of the floating toolbar; no timers or state are written to disk.
pub struct FullscreenControls {
    last_activity: Instant,
    pub toolbar_rectangle: Option<eframe::egui::Rect>,
}

impl Default for FullscreenControls {
    fn default() -> Self {
        Self {
            last_activity: Instant::now(),
            toolbar_rectangle: None,
        }
    }
}

impl FullscreenControls {
    pub fn reveal(&mut self, now: Instant) {
        self.last_activity = now;
    }

    pub fn visible(&mut self, now: Instant, activity: bool, keep_visible: bool) -> bool {
        if activity || keep_visible {
            self.reveal(now);
        }
        now.saturating_duration_since(self.last_activity) < Duration::from_millis(2500)
    }
}
