#[cfg(test)]
mod policy;
pub(crate) use campfire_domain::chat::retention::RetentionPeriod;
#[cfg(test)]
pub(crate) use policy::JsonRetentionSettings;

use super::{HistoryRecord, HistoryStorage, is_room_id};
use anyhow::Result;
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};

#[derive(Default)]
pub(crate) struct CleanupSummary {
    pub(crate) removed_messages: u64,
    pub(crate) updated_files: u64,
    pub(crate) busy_rooms: Vec<String>,
    pub(crate) preserved_unknown_lines: u64,
    pub(crate) failed_files: u64,
    pub(crate) cancelled: bool,
}
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the Iced retention screen is pending")
)]
pub(crate) enum CleanupEvent {
    Pruned { room_id: String, cutoff: u64 },
    Finished(CleanupSummary),
    Failed(String),
}
pub(crate) struct CleanupJob {
    cancelled: Arc<AtomicBool>,
    events: mpsc::Receiver<CleanupEvent>,
    worker: Option<JoinHandle<()>>,
}
impl CleanupJob {
    pub(crate) fn start(
        storage: HistoryStorage,
        period: RetentionPeriod,
        rooms: Option<Vec<String>>,
    ) -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopped = cancelled.clone();
        let (events, receiver) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("campfire-history-retention".into())
            .spawn(move || {
                let result = cleanup(&storage, period, rooms.as_deref(), &stopped, &events);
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
    pub(crate) fn poll(&self) -> Result<Option<CleanupEvent>> {
        match self.events.try_recv() {
            Ok(event) => Ok(Some(event)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("Очистка истории прервана"),
        }
    }
    pub(crate) fn stop_and_drain(mut self) -> Vec<CleanupEvent> {
        self.stop_worker();
        self.events.try_iter().collect()
    }
    fn stop_worker(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Drop for CleanupJob {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

fn cleanup(
    storage: &HistoryStorage,
    period: RetentionPeriod,
    rooms: Option<&[String]>,
    cancelled: &AtomicBool,
    events: &mpsc::Sender<CleanupEvent>,
) -> Result<CleanupSummary> {
    let mut summary = CleanupSummary::default();
    let Some(cutoff) = period.cutoff(crate::clock::timestamp()) else {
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
        if rooms.is_some_and(|rooms| !rooms.iter().any(|room| room == room_id)) {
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
                    cutoff,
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

fn prune_room(
    storage: &HistoryStorage,
    room_id: &str,
    cutoff: u64,
    cancelled: &AtomicBool,
    before_commit: impl FnOnce(),
) -> Result<PruneResult> {
    prune_room_with_commit_hooks(storage, room_id, cutoff, cancelled, before_commit, || {})
}

fn prune_room_with_commit_hooks(
    storage: &HistoryStorage,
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
            if let Ok(record) = serde_json::from_slice::<HistoryRecord>(bytes) {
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
#[cfg(test)]
mod tests;
