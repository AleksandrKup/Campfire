//! File-backed room history and its indexes.

mod archive;
mod message_changes;
mod pending;
mod ports;
mod reactions;
mod records;
mod retention;
mod rewrite;
mod search;
mod search_query;
mod timeline;

pub use message_changes::SaveEvent;
pub use reactions::LoadedReactions;
pub use retention::JsonRetentionSettings;
pub use search::FilesystemHistorySearch;
pub use timeline::{Index, Row, Startup};

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    pub use super::archive::test_support::*;
    pub use super::message_changes::test_support::*;
    pub use super::pending::test_support::*;
    pub use super::reactions::test_support::*;
    pub use super::retention::test_support::*;
    pub use super::timeline::test_support::*;
}

use anyhow::{Context, Result, ensure};
use campfire_domain::chat::ChatMessage;
use records::{RecordLine, read_record_line};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Reply metadata supplied by the chat transport, including its decoding rules.
pub trait Reply: Clone + Serialize + DeserializeOwned + Send + Sync + 'static {}
impl<T: Clone + Serialize + DeserializeOwned + Send + Sync + 'static> Reply for T {}

#[derive(Clone, Deserialize)]
#[serde(bound(deserialize = "R: DeserializeOwned"))]
pub struct HistoryRecord<R: Reply> {
    #[serde(flatten)]
    pub message: ChatMessage<R>,
    #[serde(default)]
    local_received_at: Option<u64>,
}
impl<R: Reply> HistoryRecord<R> {
    pub fn received_at(&self) -> u64 {
        self.local_received_at.unwrap_or(self.message.timestamp)
    }
}

#[derive(Clone)]
pub struct HistoryStorage<R: Reply> {
    directory: PathBuf,
    generations: Arc<Mutex<HashMap<String, u64>>>,
    pending: Arc<pending::PendingHistory<R>>,
    timeline_cache: Arc<timeline::CheckpointCache>,
    valid_author: fn(&str) -> bool,
}

impl<R: Reply> HistoryStorage<R> {
    #[cfg(feature = "test-support")]
    pub fn pause_appends(&self) -> std::sync::MutexGuard<'_, HashMap<String, u64>> {
        self.generations.lock().unwrap()
    }
    /// Open a room archive with the transport's authenticated author format.
    pub fn new(directory: PathBuf, valid_author: fn(&str) -> bool) -> Self {
        Self {
            directory,
            generations: Arc::default(),
            pending: Arc::default(),
            timeline_cache: Arc::default(),
            valid_author,
        }
    }

    fn room_path(&self, room_id: &str) -> Result<PathBuf> {
        ensure!(
            is_room_id(room_id),
            "Неверный идентификатор истории комнаты"
        );
        Ok(self.directory.join(format!("{room_id}.jsonl")))
    }

    #[cfg(feature = "test-support")]
    pub fn append(&self, room_id: &str, message: &ChatMessage<R>, received_at: u64) -> Result<()> {
        self.append_located(room_id, message, received_at)
            .map(|_| ())
    }

    fn append_located(
        &self,
        room_id: &str,
        message: &ChatMessage<R>,
        received_at: u64,
    ) -> Result<u64> {
        #[derive(Serialize)]
        struct SavedMessage<'a, R> {
            #[serde(flatten)]
            message: &'a ChatMessage<R>,
            local_received_at: u64,
        }
        let path = self.room_path(room_id)?;
        let mut bytes = serde_json::to_vec(&SavedMessage {
            message,
            local_received_at: received_at,
        })?;
        bytes.push(b'\n');
        let _exclusive_history_write = self
            .generations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure_regular_or_missing(&path)?;
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        let original_length = file.metadata()?.len();
        let mut offset = original_length;
        if offset > 0 {
            file.seek(SeekFrom::End(-1))?;
            let mut last_byte = [0];
            file.read_exact(&mut last_byte)?;
            // An interrupted record must not swallow the next complete message.
            if last_byte != *b"\n" {
                file.write_all(b"\n")?;
                offset += 1;
            }
        }
        if let Err(error) = file.write_all(&bytes) {
            let _ = file.set_len(original_length);
            return Err(error.into());
        }
        Ok(offset)
    }

    #[cfg(feature = "test-support")]
    pub fn load(&self, room_id: &str) -> Result<Vec<HistoryRecord<R>>> {
        let mut messages = vec![];
        // Persistence tests must only see rows actually committed to disk.
        self.visit_snapshot(room_id, &[], |record| messages.push(record))?;
        Ok(messages)
    }

    fn visit(&self, room_id: &str, consume: impl FnMut(HistoryRecord<R>)) -> Result<()> {
        // Snapshot before opening the journal. A retry can append and dequeue
        // a record at any point during a scan.
        let queued = self.pending_room_messages(room_id);
        self.visit_snapshot(room_id, &queued, consume)
    }

    fn visit_snapshot(
        &self,
        room_id: &str,
        queued: &[Arc<HistoryRecord<R>>],
        mut consume: impl FnMut(HistoryRecord<R>),
    ) -> Result<()> {
        // Only index the queued tail. A committed revision takes precedence
        // over its earlier copy, including when a file was deleted.
        let mut remaining: HashMap<&str, HashSet<&str>> = HashMap::new();
        for record in queued {
            remaining
                .entry(&record.message.author)
                .or_default()
                .insert(&record.message.id);
        }
        let mut take_queued = |message: &ChatMessage<R>| {
            remaining
                .get_mut(message.author.as_str())
                .is_some_and(|ids| ids.remove(message.id.as_str()))
        };
        if let Some(mut reader) = self.snapshot_reader(room_id, queued)? {
            loop {
                let bytes = match read_record_line(&mut reader, &mut |_| Ok(()), None)? {
                    RecordLine::End => break,
                    RecordLine::Bytes(bytes) => bytes,
                    RecordLine::Oversized => continue,
                };
                let Some(record) = decode_record(&bytes) else {
                    continue;
                };
                if !queued.is_empty() {
                    take_queued(&record.message);
                }
                consume(record);
            }
        }
        for record in queued {
            if take_queued(&record.message) {
                consume(record.as_ref().clone());
            }
        }
        Ok(())
    }

    fn snapshot_reader(
        &self,
        room: &str,
        queued: &[Arc<HistoryRecord<R>>],
    ) -> Result<Option<BufReader<File>>> {
        match self.timeline_reader(room) {
            Err(error) if !queued.is_empty() => {
                eprintln!("history read while messages are pending: {error:#}");
                Ok(None)
            }
            result => result,
        }
    }

    fn timeline_reader(&self, room: &str) -> Result<Option<BufReader<File>>> {
        let path = self.room_path(room)?;
        ensure_regular_or_missing(&path)?;
        match File::open(path) {
            Ok(file) => Ok(Some(BufReader::new(file))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

fn decode_record<R: Reply>(bytes: &[u8]) -> Option<HistoryRecord<R>> {
    serde_json::from_slice::<HistoryRecord<R>>(bytes)
        .or_else(|_| {
            // Preserve readable messages whose optional receipt metadata is unknown.
            serde_json::from_slice::<ChatMessage<R>>(bytes).map(|message| HistoryRecord {
                message,
                local_received_at: Some(u64::MAX),
            })
        })
        .ok()
}

fn is_room_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn ensure_regular_or_missing(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "История не является обычным файлом"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("Не удалось проверить файл истории"),
    }
    Ok(())
}
