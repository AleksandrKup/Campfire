use campfire_application::chat::attachment_storage::DownloadStop;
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
    Sending,
    Confirming,
    Complete,
    Cancelled,
    Failed(String),
}
impl TransferPhase {
    pub fn cancellable(&self) -> bool {
        matches!(self, Self::Waiting | Self::Receiving | Self::Sending)
    }
    pub fn active(&self) -> bool {
        self.cancellable() || matches!(self, Self::Saving | Self::Confirming)
    }
}
struct TransferState {
    phase: TransferPhase,
    finished: Option<Instant>,
}
pub struct TransferProgress {
    total: u64,
    transferred: AtomicU64,
    resumed: AtomicU64,
    started: Instant,
    state: Mutex<TransferState>,
    cancellation: tokio::sync::watch::Sender<Option<DownloadStop>>,
}
#[derive(Clone, Debug)]
pub struct TransferSnapshot {
    pub phase: TransferPhase,
    pub transferred: u64,
    pub resumed: u64,
    pub total: u64,
    pub bytes_per_second: f64,
}

#[derive(Clone, Debug)]
pub struct OutgoingTransfer {
    pub attachment_id: String,
    pub name: String,
    pub recipient: String,
    pub progress: TransferSnapshot,
}
#[derive(Debug)]
struct TransferCancelled(&'static str);
impl std::fmt::Display for TransferCancelled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}
impl std::error::Error for TransferCancelled {}
pub fn cancellation_error() -> anyhow::Error {
    anyhow::Error::new(TransferCancelled("attachment download cancelled"))
}
pub(super) fn upload_cancellation_error() -> anyhow::Error {
    anyhow::Error::new(TransferCancelled("attachment upload cancelled"))
}
impl TransferProgress {
    pub fn new(total: u64) -> Self {
        let (cancellation, _) = tokio::sync::watch::channel(None);
        Self {
            total,
            transferred: AtomicU64::new(0),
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
        let transferred = self.transferred.load(Ordering::Relaxed);
        let resumed = self.resumed.load(Ordering::Relaxed);
        let elapsed = state
            .finished
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(self.started)
            .as_secs_f64();
        TransferSnapshot {
            phase: state.phase.clone(),
            transferred,
            resumed,
            total: self.total,
            bytes_per_second: if elapsed > 0.0 {
                transferred.saturating_sub(resumed) as f64 / elapsed
            } else {
                0.0
            },
        }
    }
    pub fn cancel(&self) {
        let state = self.state.lock().unwrap();
        if state.phase.cancellable() {
            self.cancellation.send_replace(Some(DownloadStop::Cancel));
        }
    }
    pub(super) fn revoke_upload(&self) {
        self.cancellation.send_replace(Some(DownloadStop::Cancel));
    }
    pub(crate) fn pause_download(&self) {
        let state = self.state.lock().unwrap();
        if state.phase.cancellable() && self.stop_request().is_none() {
            self.cancellation.send_replace(Some(DownloadStop::Pause));
        }
    }

    pub(super) fn stop_request(&self) -> Option<DownloadStop> {
        *self.cancellation.borrow()
    }

    pub(super) fn discard_partial(&self) -> bool {
        self.stop_request() == Some(DownloadStop::Cancel)
    }
    pub(crate) fn resume_from(&self, bytes: u64) {
        self.resumed.store(bytes, Ordering::Relaxed);
        self.transferred.store(bytes, Ordering::Relaxed);
    }
    pub async fn cancelled(&self) {
        let mut cancellation = self.cancellation.subscribe();
        let _ = cancellation.wait_for(Option::is_some).await;
    }
    pub fn receiving(&self) {
        self.state.lock().unwrap().phase = TransferPhase::Receiving;
    }
    pub(super) fn sending(&self) {
        self.state.lock().unwrap().phase = TransferPhase::Sending;
    }
    pub fn advance(&self, bytes: usize) {
        self.transferred.fetch_add(bytes as u64, Ordering::Relaxed);
    }
    pub fn begin_saving(&self) -> bool {
        self.begin_final_phase(TransferPhase::Saving)
    }
    pub(super) fn begin_confirming(&self) -> bool {
        self.begin_final_phase(TransferPhase::Confirming)
    }
    fn begin_final_phase(&self, phase: TransferPhase) -> bool {
        let mut state = self.state.lock().unwrap();
        if self.stop_request().is_some() {
            return false;
        }
        state.phase = phase;
        true
    }
    pub fn complete(&self) {
        self.finish(TransferPhase::Complete);
    }
    pub(crate) fn is_cancelled(&self) -> bool {
        self.state.lock().unwrap().phase == TransferPhase::Cancelled
    }
    pub(super) fn is_active(&self) -> bool {
        self.state.lock().unwrap().phase.active()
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

#[cfg(feature = "test-support")]
pub fn upload_cancellation_preserves_other_recipients_and_snapshot_metadata() {
    let uploads = super::uploads::Uploads::default();
    let attachment = super::Attachment {
        id: "file-a".into(),
        name: "archive.zip".into(),
        size: 100,
        sha256: "a".repeat(64),
    };
    let first = uploads.start("peer-a", &attachment, 25).unwrap();
    let second = uploads.start("peer-b", &attachment, 0).unwrap();
    let other = uploads
        .start(
            "peer-a",
            &super::Attachment {
                id: "file-b".into(),
                ..attachment.clone()
            },
            0,
        )
        .unwrap();
    let snapshot = uploads.snapshot();
    let resumed = snapshot
        .iter()
        .find(|upload| upload.attachment_id == "file-a" && upload.recipient == "peer-a")
        .unwrap();
    assert_eq!(resumed.name, "archive.zip");
    assert_eq!(resumed.progress.resumed, 25);
    assert_eq!(resumed.progress.transferred, 25);
    uploads.cancel("file-a", "peer-a");
    assert!(first.stop_request().is_some());
    assert!(second.stop_request().is_none());
    assert!(other.stop_request().is_none());
    first.fail(&upload_cancellation_error());
    assert_eq!(first.snapshot().phase, TransferPhase::Cancelled);
    second.complete();
    other.complete();
    assert!(uploads.pause_when_idle().is_some());
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn cancellation_cannot_report_a_committed_file_as_cancelled() {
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
        assert!(saved.stop_request().is_none());
        saved.complete();
        saved.cancel();
        let first = saved.snapshot();
        let second = saved.snapshot();
        assert_eq!(first.phase, TransferPhase::Complete);
        assert_eq!(first.transferred, 10);
        assert_eq!(first.bytes_per_second, second.bytes_per_second);
    }
}
