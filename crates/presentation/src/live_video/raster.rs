//! One ready image and one GPU upload per tile, even when decoding outruns drawing.
use std::sync::{Arc, OnceLock, Weak};

// Only the tile and the renderer own the result. Dropping the tile's reference
// prevents a late allocation from staying alive in an unread channel.
pub(super) struct Completion<T>(Arc<OnceLock<T>>);

impl<T> Completion<T> {
    pub(super) fn complete(self, allocation: T) {
        let _ = self.0.set(allocation);
    }
}

struct Pending<T> {
    frame: u64,
    result: Arc<OnceLock<T>>,
}

pub(super) struct Uploads<T> {
    peer: Option<String>,
    current: Option<(u64, T)>,
    pending: Option<Pending<T>>,
    retired: Option<Weak<OnceLock<T>>>,
    failed: Option<u64>,
}

impl<T> Default for Uploads<T> {
    fn default() -> Self {
        Self {
            peer: None,
            current: None,
            pending: None,
            retired: None,
            failed: None,
        }
    }
}

impl<T> Uploads<T> {
    pub(super) fn select(&mut self, peer: Option<&str>) -> bool {
        let changed = self.peer.as_deref() != peer;
        if changed {
            self.peer = peer.map(str::to_owned);
            self.current = None;
            self.failed = None;
            // Keep the one-upload limit across peer switches, without owning
            // the previous image when its renderer callback eventually fires.
            if let Some(pending) = self.pending.take() {
                self.retired = Some(Arc::downgrade(&pending.result));
            }
        }
        self.poll();
        changed
    }

    pub(super) fn poll(&mut self) {
        if self
            .retired
            .as_ref()
            .is_some_and(|job| job.strong_count() == 0)
        {
            self.retired = None;
        }
        let Some(pending) = &mut self.pending else {
            return;
        };
        // The callback consumes its only token. Once we are the sole owner,
        // an empty cell means the renderer rejected or cancelled the upload.
        let Some(result) = Arc::get_mut(&mut pending.result) else {
            return;
        };
        if let Some(allocation) = result.take() {
            self.current = Some((pending.frame, allocation));
            self.failed = None;
        } else {
            self.failed = Some(pending.frame);
        }
        self.pending = None;
    }

    pub(super) fn needs_upload(&self, peer: &str, frame: u64) -> bool {
        self.peer.as_deref() != Some(peer) || !self.processed(frame)
    }

    fn processed(&self, frame: u64) -> bool {
        self.current
            .as_ref()
            .is_some_and(|(ready, _)| *ready == frame)
            || self.failed == Some(frame)
    }

    pub(super) fn begin(&mut self, frame: u64) -> Option<Completion<T>> {
        self.peer.as_ref()?;
        if self.is_pending() || self.processed(frame) {
            return None;
        }
        let result = Arc::new(OnceLock::new());
        self.pending = Some(Pending {
            frame,
            result: result.clone(),
        });
        Some(Completion(result))
    }

    pub(super) fn current(&self) -> Option<&(u64, T)> {
        self.current.as_ref()
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some() || (self.peer.is_some() && self.retired.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn still_frame_needs_a_follow_up_only_on_first_show_or_replacement() {
        let mut uploads = Uploads::default();
        assert!(uploads.needs_upload("first", 1));
        uploads.select(Some("first"));
        uploads.begin(1).unwrap().complete(10);
        uploads.poll();
        assert!(!uploads.needs_upload("first", 1));
        assert!(uploads.needs_upload("second", 1));
        assert!(uploads.needs_upload("first", 2));
        drop(uploads.begin(2).unwrap());
        uploads.poll();
        assert!(!uploads.needs_upload("first", 2));
        uploads.select(None);
        assert!(uploads.needs_upload("first", 1));
    }

    #[test]
    fn a_slow_upload_keeps_the_ready_frame_and_skips_superseded_work() {
        let mut uploads = Uploads::default();
        uploads.select(Some("peer"));
        uploads.begin(1).unwrap().complete(10);
        uploads.poll();
        let pending = uploads.begin(2).unwrap();
        for id in 3..10_000 {
            uploads.select(Some("peer"));
            assert!(uploads.begin(id).is_none());
            assert_eq!(uploads.current(), Some(&(1, 10)));
        }
        pending.complete(20);
        uploads.poll();
        assert_eq!(uploads.current(), Some(&(2, 20)));
        uploads.begin(10_000).unwrap().complete(30);
        uploads.poll();
        assert_eq!(uploads.current(), Some(&(10_000, 30)));
    }

    #[test]
    fn late_completion_cannot_show_another_peer_or_bypass_the_upload_bound() {
        let mut uploads = Uploads::<usize>::default();
        uploads.select(Some("old"));
        let pending = uploads.begin(1).unwrap();
        uploads.select(None);
        uploads.select(Some("new"));
        assert!(uploads.begin(2).is_none());
        pending.complete(10);
        uploads.poll();
        assert!(uploads.current().is_none());
        assert!(uploads.begin(2).is_some());
    }

    #[test]
    fn failed_or_disconnected_uploads_keep_the_last_good_frame_and_allow_recovery() {
        let mut uploads = Uploads::default();
        uploads.select(Some("peer"));
        uploads.begin(1).unwrap().complete(10);
        uploads.poll();
        drop(uploads.begin(2).unwrap());
        uploads.poll();
        assert_eq!(uploads.current(), Some(&(1, 10)));
        assert!(uploads.begin(2).is_none());
        drop(uploads.begin(3).unwrap());
        uploads.poll();
        assert_eq!(uploads.current(), Some(&(1, 10)));
        assert!(uploads.begin(3).is_none());
        assert!(uploads.begin(4).is_some());
    }

    #[test]
    fn reentering_the_same_peer_does_not_accept_a_previous_session_upload() {
        let mut uploads = Uploads::<usize>::default();
        uploads.select(Some("peer"));
        let previous = uploads.begin(1).unwrap();
        uploads.select(None);
        uploads.select(Some("peer"));
        assert!(uploads.begin(2).is_none());
        previous.complete(10);
        uploads.poll();
        assert!(uploads.current().is_none());
        uploads.begin(2).unwrap().complete(20);
        uploads.poll();
        assert_eq!(uploads.current(), Some(&(2, 20)));
    }

    #[test]
    fn hiding_a_tile_releases_ready_and_late_allocations_even_without_another_paint() {
        let mut uploads = Uploads::default();
        uploads.select(Some("peer"));
        let allocation = Arc::new(());
        uploads.begin(1).unwrap().complete(allocation.clone());
        uploads.poll();
        let pending = uploads.begin(2).unwrap();
        assert_eq!(Arc::strong_count(&allocation), 2);
        uploads.select(None);
        assert!(!uploads.is_pending());
        assert_eq!(Arc::strong_count(&allocation), 1);
        pending.complete(allocation.clone());
        assert_eq!(Arc::strong_count(&allocation), 1);
    }
}
