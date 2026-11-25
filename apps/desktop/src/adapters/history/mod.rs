pub(crate) mod archive;
#[cfg(test)]
mod direct_messages;
pub(crate) mod iced_search;
pub(crate) mod message_changes;
mod pending;
mod ports;
pub(crate) mod reactions;
mod records;
pub(crate) mod retention;
mod rewrite;
pub(crate) mod search_query;
pub(crate) mod timeline;
pub(crate) use ports::{DesktopHistory, HistoryService, start};

use crate::chat::ChatMessage;
use anyhow::{Context, Result, ensure};
use records::{RecordLine, read_record_line};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Clone, Deserialize)]
pub(crate) struct HistoryRecord {
    #[serde(flatten)]
    pub(crate) message: ChatMessage,
    #[serde(default)]
    local_received_at: Option<u64>,
}
impl HistoryRecord {
    pub(crate) fn received_at(&self) -> u64 {
        self.local_received_at.unwrap_or(self.message.timestamp)
    }
}

#[derive(Clone)]
pub(crate) struct HistoryStorage {
    directory: PathBuf,
    generations: Arc<Mutex<HashMap<String, u64>>>,
    pending: Arc<pending::PendingHistory>,
    timeline_cache: Arc<timeline::CheckpointCache>,
}

impl HistoryStorage {
    #[cfg(test)]
    pub(crate) fn pause_appends(&self) -> std::sync::MutexGuard<'_, HashMap<String, u64>> {
        self.generations.lock().unwrap()
    }
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            generations: Arc::default(),
            pending: Arc::default(),
            timeline_cache: Arc::default(),
        }
    }

    fn room_path(&self, room_id: &str) -> Result<PathBuf> {
        ensure!(
            is_room_id(room_id),
            "Неверный идентификатор истории комнаты"
        );
        Ok(self.directory.join(format!("{room_id}.jsonl")))
    }

    #[cfg(test)]
    pub(crate) fn append(
        &self,
        room_id: &str,
        message: &ChatMessage,
        received_at: u64,
    ) -> Result<()> {
        self.append_located(room_id, message, received_at)
            .map(|_| ())
    }

    pub(crate) fn append_located(
        &self,
        room_id: &str,
        message: &ChatMessage,
        received_at: u64,
    ) -> Result<u64> {
        #[derive(Serialize)]
        struct SavedMessage<'a> {
            #[serde(flatten)]
            message: &'a ChatMessage,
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

    #[cfg(test)]
    pub(crate) fn load(&self, room_id: &str) -> Result<Vec<HistoryRecord>> {
        let mut messages = vec![];
        self.visit(room_id, |record| messages.push(record))?;
        Ok(messages)
    }

    pub(crate) fn visit(
        &self,
        room_id: &str,
        mut consume: impl FnMut(HistoryRecord),
    ) -> Result<()> {
        let path = self.room_path(room_id)?;
        ensure_regular_or_missing(&path)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut reader = BufReader::new(file);
        loop {
            match read_record_line(&mut reader, &mut |_| Ok(()), None)? {
                RecordLine::End => break,
                RecordLine::Bytes(bytes) => {
                    if let Some(record) = decode_record(&bytes) {
                        consume(record);
                    }
                }
                RecordLine::Oversized => {}
            }
        }
        Ok(())
    }
}

fn decode_record(bytes: &[u8]) -> Option<HistoryRecord> {
    serde_json::from_slice::<HistoryRecord>(bytes)
        .or_else(|_| {
            // Preserve readable messages whose optional receipt metadata is unknown.
            serde_json::from_slice::<ChatMessage>(bytes).map(|message| HistoryRecord {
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
