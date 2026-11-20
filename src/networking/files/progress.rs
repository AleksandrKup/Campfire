use std::{
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

#[derive(Clone, Debug, PartialEq)]
pub enum TransferPhase {
    Waiting,
    Receiving,
    Saving,
    Complete,
    Cancelled,
    Failed(String),
}
impl TransferPhase {
    pub fn cancellable(&self) -> bool {
        matches!(self, Self::Waiting | Self::Receiving)
    }
    pub fn active(&self) -> bool {
        self.cancellable() || matches!(self, Self::Saving)
    }
}
struct TransferState {
    phase: TransferPhase,
    finished: Option<Instant>,
}
pub struct TransferProgress {
    total: u64,
    received: AtomicU64,
    resumed: AtomicU64,
    started: Instant,
    state: Mutex<TransferState>,
    cancellation: tokio::sync::watch::Sender<bool>,
}
pub struct TransferSnapshot {
    pub phase: TransferPhase,
    pub received: u64,
    pub resumed: u64,
    pub total: u64,
    pub bytes_per_second: f64,
}
#[derive(Debug)]
struct TransferCancelled;
impl std::fmt::Display for TransferCancelled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Скачивание отменено")
    }
}
impl std::error::Error for TransferCancelled {}
pub fn cancellation_error() -> anyhow::Error {
    anyhow::Error::new(TransferCancelled)
}
impl TransferProgress {
    pub fn new(total: u64) -> Self {
        let (cancellation, _) = tokio::sync::watch::channel(false);
        Self {
            total,
            received: AtomicU64::new(0),
            resumed: AtomicU64::new(0),
            started: Instant::now(),
            state: Mutex::new(TransferState {
                phase: TransferPhase::Waiting,
                finished: None,
            }),
            cancellation,
        }
    }
    pub fn snapshot(&self) -> TransferSnapshot {
        let state = self.state.lock().unwrap();
        let received = self.received.load(Ordering::Relaxed);
        let elapsed = state
            .finished
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(self.started)
            .as_secs_f64();
        TransferSnapshot {
            phase: state.phase.clone(),
            received,
            resumed: self.resumed.load(Ordering::Relaxed),
            total: self.total,
            bytes_per_second: if elapsed > 0.0 {
                received.saturating_sub(self.resumed.load(Ordering::Relaxed)) as f64 / elapsed
            } else {
                0.0
            },
        }
    }
    pub fn cancel(&self) {
        let state = self.state.lock().unwrap();
        if state.phase.cancellable() {
            self.cancellation.send_replace(true);
        }
    }
    pub(crate) fn cancellation_requested(&self) -> bool {
        *self.cancellation.borrow()
    }
    pub(crate) fn resume_from(&self, bytes: u64) {
        self.resumed.store(bytes, Ordering::Relaxed);
        self.received.store(bytes, Ordering::Relaxed);
    }
    pub async fn cancelled(&self) {
        let mut cancellation = self.cancellation.subscribe();
        let _ = cancellation.wait_for(|cancelled| *cancelled).await;
    }
    pub fn receiving(&self) {
        self.state.lock().unwrap().phase = TransferPhase::Receiving;
    }
    pub fn advance(&self, bytes: usize) {
        self.received.fetch_add(bytes as u64, Ordering::Relaxed);
    }
    pub fn begin_saving(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if *self.cancellation.borrow() {
            return false;
        }
        state.phase = TransferPhase::Saving;
        true
    }
    pub fn complete(&self) {
        self.finish(TransferPhase::Complete);
    }
    pub fn fail(&self, error: &anyhow::Error) {
        let phase = if error.is::<TransferCancelled>() {
            TransferPhase::Cancelled
        } else {
            TransferPhase::Failed(format!("{error:#}"))
        };
        self.finish(phase);
    }
    fn finish(&self, phase: TransferPhase) {
        let mut state = self.state.lock().unwrap();
        state.phase = phase;
        state.finished = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_cannot_report_a_committed_file_as_cancelled() {
        let cancelled = TransferProgress::new(10);
        cancelled.cancel();
        assert!(!cancelled.begin_saving());
        cancelled.fail(&cancellation_error());
        assert_eq!(cancelled.snapshot().phase, TransferPhase::Cancelled);
        cancelled.fail(&anyhow::anyhow!("Temporary file cleanup failed"));
        assert!(matches!(
            cancelled.snapshot().phase,
            TransferPhase::Failed(_)
        ));
        let saved = TransferProgress::new(10);
        saved.advance(10);
        assert!(saved.begin_saving());
        saved.cancel();
        assert!(!*saved.cancellation.borrow());
        saved.complete();
        saved.cancel();
        let first = saved.snapshot();
        let second = saved.snapshot();
        assert_eq!(first.phase, TransferPhase::Complete);
        assert_eq!(first.received, 10);
        assert_eq!(first.bytes_per_second, second.bytes_per_second);
    }
}
