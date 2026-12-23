//! One ready image and one GPU upload per tile, even when decoding outruns drawing.
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

struct Pending<T> {
    generation: u64,
    frame: u64,
    result: Receiver<Result<T, ()>>,
}

pub(super) struct Uploads<T> {
    peer: Option<String>,
    generation: u64,
    current: Option<(u64, T)>,
    pending: Option<Pending<T>>,
    failed: Option<u64>,
}

impl<T> Default for Uploads<T> {
    fn default() -> Self {
        Self {
            peer: None,
            generation: 0,
            current: None,
            pending: None,
            failed: None,
        }
    }
}

impl<T> Uploads<T> {
    pub(super) fn select(&mut self, peer: Option<&str>) {
        if self.peer.as_deref() != peer {
            self.generation = self.generation.wrapping_add(1);
            self.peer = peer.map(str::to_owned);
            self.current = None;
            self.failed = None;
            // Keep the in-flight job until it completes. Starting another job on
            // every peer switch would bypass our upload bound.
        }
        self.poll();
    }

    pub(super) fn poll(&mut self) {
        let Some(pending) = &self.pending else { return };
        let result = match pending.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(()),
            Ok(result) => result,
        };
        let pending = self.pending.take().unwrap();
        if self.generation != pending.generation {
            return;
        }
        match result {
            Ok(allocation) => {
                self.current = Some((pending.frame, allocation));
                self.failed = None;
            }
            Err(()) => self.failed = Some(pending.frame),
        }
    }

    pub(super) fn begin(&mut self, frame: u64) -> Option<SyncSender<Result<T, ()>>> {
        self.peer.as_ref()?;
        if self.pending.is_some()
            || self
                .current
                .as_ref()
                .is_some_and(|(ready, _)| *ready == frame)
            || self.failed == Some(frame)
        {
            return None;
        }
        let (completion, result) = mpsc::sync_channel(1);
        self.pending = Some(Pending {
            generation: self.generation,
            frame,
            result,
        });
        Some(completion)
    }

    pub(super) fn current(&self) -> Option<&(u64, T)> {
        self.current.as_ref()
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_slow_upload_keeps_the_ready_frame_and_skips_superseded_work() {
        let mut uploads = Uploads::default();
        uploads.select(Some("peer"));
        uploads.begin(1).unwrap().send(Ok(10)).unwrap();
        uploads.poll();
        let pending = uploads.begin(2).unwrap();
        for id in 3..10_000 {
            uploads.select(Some("peer"));
            assert!(uploads.begin(id).is_none());
            assert_eq!(uploads.current(), Some(&(1, 10)));
        }
        pending.send(Ok(20)).unwrap();
        uploads.poll();
        assert_eq!(uploads.current(), Some(&(2, 20)));
        uploads.begin(10_000).unwrap().send(Ok(30)).unwrap();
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
        pending.send(Ok(10)).unwrap();
        uploads.poll();
        assert!(uploads.current().is_none());
        assert!(uploads.begin(2).is_some());
    }

    #[test]
    fn failed_or_disconnected_uploads_keep_the_last_good_frame_and_allow_recovery() {
        let mut uploads = Uploads::default();
        uploads.select(Some("peer"));
        uploads.begin(1).unwrap().send(Ok(10)).unwrap();
        uploads.poll();
        uploads.begin(2).unwrap().send(Err(())).unwrap();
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
        previous.send(Ok(10)).unwrap();
        uploads.poll();
        assert!(uploads.current().is_none());
        uploads.begin(2).unwrap().send(Ok(20)).unwrap();
        uploads.poll();
        assert_eq!(uploads.current(), Some(&(2, 20)));
    }

    #[test]
    fn closing_a_tile_releases_ready_and_late_allocations() {
        let mut uploads = Uploads::default();
        uploads.select(Some("peer"));
        let allocation = Arc::new(());
        uploads
            .begin(1)
            .unwrap()
            .send(Ok(allocation.clone()))
            .unwrap();
        uploads.poll();
        let pending = uploads.begin(2).unwrap();
        assert_eq!(Arc::strong_count(&allocation), 2);
        drop(uploads);
        assert_eq!(Arc::strong_count(&allocation), 1);
        assert!(pending.try_send(Ok(allocation.clone())).is_err());
        assert_eq!(Arc::strong_count(&allocation), 1);
    }
}
