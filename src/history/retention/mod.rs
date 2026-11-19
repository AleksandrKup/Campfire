mod policy;
pub(crate) use policy::{RetentionPeriod, RetentionPolicy};

use super::{HistoryRecord, HistoryStorage, RecordLine, is_room_id, read_record_line};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};

const MAX_APPEND_TAIL_BYTES: u64 = 1024 * 1024;

#[derive(Default)]
pub(crate) struct CleanupSummary {
    pub(crate) removed_messages: u64,
    pub(crate) updated_files: u64,
    pub(crate) busy_rooms: Vec<String>,
    pub(crate) preserved_unknown_lines: u64,
    pub(crate) failed_files: u64,
    pub(crate) cancelled: bool,
}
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
    let Some(cutoff) = period.cutoff(crate::networking::room::timestamp()) else {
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
    }
    Ok(summary)
}

enum PruneResult {
    Unchanged { unknown: u64 },
    Pruned { removed: u64, unknown: u64 },
    Busy,
}

struct ReplacementFile {
    path: PathBuf,
    writer: Option<BufWriter<File>>,
}
impl ReplacementFile {
    fn new(storage: &HistoryStorage) -> Result<Self> {
        let path = storage.directory.join(format!(
            ".retention-{}.tmp",
            crate::networking::room::random_id()
        ));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self {
            path,
            writer: Some(BufWriter::new(file)),
        })
    }
    fn writer(&mut self) -> &mut BufWriter<File> {
        self.writer
            .as_mut()
            .expect("History replacement writer is open")
    }
    fn sync(&mut self) -> Result<()> {
        self.writer().flush()?;
        self.writer().get_ref().sync_all()?;
        Ok(())
    }
}
impl Drop for ReplacementFile {
    fn drop(&mut self) {
        self.writer.take();
        let _ = fs::remove_file(&self.path);
    }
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
    let path = storage.room_path(room_id)?;
    let (file, initial_length, generation) = {
        let generations = storage
            .generations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        super::ensure_regular_or_missing(&path)?;
        let file = File::open(&path)?;
        let length = file.metadata()?.len();
        (
            file,
            length,
            generations.get(room_id).copied().unwrap_or_default(),
        )
    };
    let mut input = BufReader::new(file.take(initial_length));
    let mut replacement = ReplacementFile::new(storage)?;
    let mut removed = 0;
    let mut unknown = 0;
    loop {
        let line = read_record_line(
            &mut input,
            &mut |bytes| {
                replacement.writer().write_all(bytes)?;
                Ok(())
            },
            Some(cancelled),
        )?;
        match line {
            RecordLine::End => break,
            RecordLine::Oversized => unknown += 1,
            RecordLine::Bytes(bytes) => {
                if let Ok(record) = serde_json::from_slice::<HistoryRecord>(&bytes) {
                    if record.received_at() < cutoff {
                        removed += 1;
                        continue;
                    }
                } else if !bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
                    unknown += 1;
                }
                replacement.writer().write_all(&bytes)?;
            }
        }
    }
    drop(input);
    if removed == 0 {
        return Ok(PruneResult::Unchanged { unknown });
    }
    replacement.sync()?;
    before_commit();
    let mut generations = storage
        .generations
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure!(!cancelled.load(Ordering::Relaxed), "Очистка отменена");
    if generations.get(room_id).copied().unwrap_or_default() != generation {
        return Ok(PruneResult::Busy);
    }
    super::ensure_regular_or_missing(&path)?;
    let mut current = File::open(&path)?;
    let current_length = current.metadata()?.len();
    if current_length < initial_length || current_length - initial_length > MAX_APPEND_TAIL_BYTES {
        return Ok(PruneResult::Busy);
    }
    // Appends use this same short lock. Preserve the entire new tail before replacing
    // the old file; the slow scan and conversion above never block the UI writer.
    current.seek(SeekFrom::Start(initial_length))?;
    let tail_length = current_length - initial_length;
    let copied = std::io::copy(&mut (&mut current).take(tail_length), replacement.writer())
        .context("Не удалось сохранить новые сообщения")?;
    ensure!(
        copied == tail_length,
        "Журнал изменился во время сохранения новых сообщений"
    );
    drop(current);
    replacement.sync()?;
    replacement.writer.take();
    before_replace();
    // Cancellation can arrive during the tail copy or the final blocking sync.
    // Recheck at the commit boundary, after all preparation has completed.
    ensure!(!cancelled.load(Ordering::Relaxed), "Очистка отменена");
    fs::rename(&replacement.path, &path)?;
    generations.insert(room_id.into(), generation.wrapping_add(1));
    Ok(PruneResult::Pruned { removed, unknown })
}

#[cfg(test)]
mod tests;
