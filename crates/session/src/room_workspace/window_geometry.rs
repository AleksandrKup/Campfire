use campfire_application::desktop::window_geometry::Geometry;
use campfire_infrastructure::storage;
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::sync::watch;

pub fn read(directory: &Path) -> Option<Geometry> {
    match storage::load_json_recover(&directory.join("window.json"), |_| Ok(())) {
        Ok(loaded) => {
            if let Some(notice) = loaded.notice {
                eprintln!("window geometry: {notice:?}");
            }
            loaded.value
        }
        Err(error) => {
            eprintln!("window geometry: {error:#}");
            None
        }
    }
}

pub(super) struct Writer {
    latest: watch::Receiver<Option<Geometry>>,
    saved: Option<Geometry>,
    save_at: Option<Instant>,
}

impl Writer {
    pub(super) fn new(latest: watch::Receiver<Option<Geometry>>) -> Self {
        Self {
            latest,
            saved: None,
            save_at: None,
        }
    }

    pub(super) fn poll(&mut self, directory: &Path, closing: bool) {
        let now = Instant::now();
        if self.latest.has_changed().unwrap_or(false) {
            self.latest.borrow_and_update();
            self.save_at = Some(now + Duration::from_millis(500));
        }
        if !closing && self.save_at.is_none_or(|deadline| now < deadline) {
            return;
        }
        if let Some(geometry) = *self.latest.borrow()
            && self.saved != Some(geometry)
        {
            match storage::save_json(&directory.join("window.json"), &geometry) {
                Ok(()) => self.saved = Some(geometry),
                Err(error) => {
                    eprintln!("window geometry: {error:#}");
                    self.save_at = Some(now + Duration::from_secs(5));
                    return;
                }
            }
        }
        self.save_at = None;
    }
}
