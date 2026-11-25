use super::{HistoryStorage, RecordLine, Reply, read_record_line};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_APPEND_TAIL_BYTES: u64 = 1024 * 1024;

pub(super) enum RecordChange {
    Keep,
    Replace(Vec<u8>),
    Remove,
}

pub(super) enum RewriteKind {
    Unchanged,
    Busy,
    Committed,
}

pub(super) struct RewriteResult {
    pub(super) kind: RewriteKind,
    pub(super) oversized_lines: u64,
}

struct ReplacementFile {
    path: PathBuf,
    writer: Option<BufWriter<File>>,
}
impl ReplacementFile {
    fn new<R: Reply>(storage: &HistoryStorage<R>) -> Result<Self> {
        let path = storage
            .directory
            .join(format!(".history-rewrite-{}.tmp", crate::random_id()));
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

/// Scan without holding the append lock, then preserve a bounded append tail
/// and replace only if no other in-process rewrite committed in the meantime.
pub(super) fn rewrite_room<R: Reply>(
    storage: &HistoryStorage<R>,
    room_id: &str,
    cancelled: &AtomicBool,
    mut transform: impl FnMut(&[u8]) -> Result<RecordChange>,
    before_commit: impl FnOnce(),
    before_replace: impl FnOnce(),
) -> Result<RewriteResult> {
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
    let mut changed = false;
    let mut oversized_lines = 0;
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
            RecordLine::Oversized => oversized_lines += 1,
            RecordLine::Bytes(bytes) => match transform(&bytes)? {
                RecordChange::Keep => replacement.writer().write_all(&bytes)?,
                RecordChange::Replace(bytes) => {
                    replacement.writer().write_all(&bytes)?;
                    changed = true;
                }
                RecordChange::Remove => changed = true,
            },
        }
    }
    drop(input);
    if !changed {
        return Ok(RewriteResult {
            kind: RewriteKind::Unchanged,
            oversized_lines,
        });
    }
    replacement.sync()?;
    before_commit();
    let mut generations = storage
        .generations
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure!(
        !cancelled.load(Ordering::Relaxed),
        "Операция с историей отменена"
    );
    if generations.get(room_id).copied().unwrap_or_default() != generation {
        return Ok(RewriteResult {
            kind: RewriteKind::Busy,
            oversized_lines,
        });
    }
    super::ensure_regular_or_missing(&path)?;
    let mut current = File::open(&path)?;
    let current_length = current.metadata()?.len();
    if current_length < initial_length || current_length - initial_length > MAX_APPEND_TAIL_BYTES {
        return Ok(RewriteResult {
            kind: RewriteKind::Busy,
            oversized_lines,
        });
    }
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
    ensure!(
        !cancelled.load(Ordering::Relaxed),
        "Операция с историей отменена"
    );
    fs::rename(&replacement.path, &path)?;
    generations.insert(room_id.into(), generation.wrapping_add(1));
    Ok(RewriteResult {
        kind: RewriteKind::Committed,
        oversized_lines,
    })
}
