//! Retention policy and background pruning for room journals.

mod policy;
pub use campfire_domain::chat::retention::RetentionPeriod;
pub use policy::JsonRetentionSettings;

use super::{HistoryRecord, HistoryStorage, Reply, is_room_id};
use anyhow::Result;
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub struct CleanupSummary {
    pub removed_messages: u64,
    pub updated_files: u64,
    pub busy_rooms: Vec<String>,
    pub preserved_unknown_lines: u64,
    pub failed_files: u64,
    pub cancelled: bool,
}
pub enum CleanupEvent {
    Pruned { room_id: String },
    Finished(CleanupSummary),
    Failed(String),
}
pub struct CleanupJob {
    cancelled: Arc<AtomicBool>,
    events: mpsc::Receiver<CleanupEvent>,
    worker: Option<JoinHandle<()>>,
}
impl CleanupJob {
    pub fn start_excluding<R: Reply>(
        storage: HistoryStorage<R>,
        period: RetentionPeriod,
        rooms: Option<Vec<String>>,
        excluded_room: Option<String>,
    ) -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopped = cancelled.clone();
        let (events, receiver) = mpsc::sync_channel(32);
        let worker = std::thread::Builder::new()
            .name("campfire-history-retention".into())
            .spawn(move || {
                let result = cleanup(
                    &storage,
                    period,
                    rooms.as_deref(),
                    excluded_room.as_deref(),
                    &stopped,
                    &events,
                );
                let event = match result {
                    Ok(summary) => CleanupEvent::Finished(summary),
                    Err(error) => {
                        CleanupEvent::Failed(format!("Не удалось очистить историю: {error}"))
                    }
                };
                let _ = events.send(event);
            })?;
        Ok(Self {
            cancelled,
            events: receiver,
            worker: Some(worker),
        })
    }
    pub fn poll(&self) -> Result<Option<CleanupEvent>> {
        match self.events.try_recv() {
            Ok(event) => Ok(Some(event)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("Очистка истории прервана"),
        }
    }
    pub fn stop_and_drain(mut self) -> Vec<CleanupEvent> {
        self.cancelled.store(true, Ordering::Relaxed);
        // Keep receiving while the worker exits because a pending commit event
        // can fill the bounded channel before the worker observes cancellation.
        let events = self.events.iter().collect();
        self.join_worker();
        events
    }
    fn join_worker(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Drop for CleanupJob {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        for _ in self.events.iter() {}
        self.join_worker();
    }
}

fn cleanup<R: Reply>(
    storage: &HistoryStorage<R>,
    period: RetentionPeriod,
    rooms: Option<&[String]>,
    excluded_room: Option<&str>,
    cancelled: &AtomicBool,
    events: &mpsc::SyncSender<CleanupEvent>,
) -> Result<CleanupSummary> {
    let mut summary = CleanupSummary::default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let Some(cutoff) = period.cutoff(now) else {
        return Ok(summary);
    };
    for entry in fs::read_dir(&storage.directory)? {
        if cancelled.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                summary.failed_files += 1;
                continue;
            }
        };
        if !entry
            .file_type()
            .is_ok_and(|kind| kind.is_file() && !kind.is_symlink())
        {
            continue;
        }
        let path = entry.path();
        if path
            .extension()
            .is_none_or(|extension| extension != "jsonl")
        {
            continue;
        }
        let Some(room_id) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| is_room_id(stem))
        else {
            continue;
        };
        if excluded_room == Some(room_id)
            || rooms.is_some_and(|rooms| !rooms.iter().any(|room| room == room_id))
        {
            continue;
        }
        match prune_room(storage, room_id, cutoff, cancelled, || {}) {
            Ok(PruneResult::Unchanged { unknown }) => summary.preserved_unknown_lines += unknown,
            Ok(PruneResult::Busy) => summary.busy_rooms.push(room_id.into()),
            Ok(PruneResult::Pruned { removed, unknown }) => {
                summary.removed_messages += removed;
                summary.preserved_unknown_lines += unknown;
                summary.updated_files += 1;
                let _ = events.send(CleanupEvent::Pruned {
                    room_id: room_id.into(),
                });
            }
            Err(_) if cancelled.load(Ordering::Relaxed) => {
                summary.cancelled = true;
                break;
            }
            Err(error) => {
                eprintln!("history retention: {error:#}");
                summary.failed_files += 1;
            }
        }
        match storage.prune_reactions(room_id, cutoff, cancelled) {
            Ok(super::rewrite::RewriteKind::Busy) => {
                if !summary.busy_rooms.iter().any(|room| room == room_id) {
                    summary.busy_rooms.push(room_id.into());
                }
            }
            Ok(_) => {}
            Err(_) if cancelled.load(Ordering::Relaxed) => {
                summary.cancelled = true;
                break;
            }
            Err(error) => {
                eprintln!("reaction retention: {error:#}");
                summary.failed_files += 1;
            }
        }
    }
    Ok(summary)
}

enum PruneResult {
    Unchanged { unknown: u64 },
    Pruned { removed: u64, unknown: u64 },
    Busy,
}

fn prune_room<R: Reply>(
    storage: &HistoryStorage<R>,
    room_id: &str,
    cutoff: u64,
    cancelled: &AtomicBool,
    before_commit: impl FnOnce(),
) -> Result<PruneResult> {
    prune_room_with_commit_hooks(storage, room_id, cutoff, cancelled, before_commit, || {})
}

fn prune_room_with_commit_hooks<R: Reply>(
    storage: &HistoryStorage<R>,
    room_id: &str,
    cutoff: u64,
    cancelled: &AtomicBool,
    before_commit: impl FnOnce(),
    before_replace: impl FnOnce(),
) -> Result<PruneResult> {
    use super::rewrite::{RecordChange, RewriteKind, rewrite_room};
    let mut removed = 0;
    let mut unknown = 0;
    let result = rewrite_room(
        storage,
        room_id,
        cancelled,
        |bytes| {
            if let Ok(record) = serde_json::from_slice::<HistoryRecord<R>>(bytes) {
                if record.received_at() < cutoff {
                    removed += 1;
                    return Ok(RecordChange::Remove);
                }
            } else if !bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
                unknown += 1;
            }
            Ok(RecordChange::Keep)
        },
        before_commit,
        before_replace,
    )?;
    let unknown = unknown + result.oversized_lines;
    Ok(match result.kind {
        RewriteKind::Unchanged => PruneResult::Unchanged { unknown },
        RewriteKind::Busy => PruneResult::Busy,
        RewriteKind::Committed => PruneResult::Pruned { removed, unknown },
    })
}
#[cfg(feature = "test-support")]
pub mod test_support;
