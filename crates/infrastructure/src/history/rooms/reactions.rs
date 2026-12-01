//! JSONL journal of each actor's reaction state in a room.

use super::{
    HistoryStorage, Reply, ensure_regular_or_missing,
    records::{RecordLine, read_record_line},
};
use crate::platform_files::is_redirected;
use anyhow::{Result, ensure};
use campfire_domain::chat::{
    identity::MessageKey,
    reactions::{ReactionBook, ReactionChange},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    sync::atomic::AtomicBool,
};

const MAX_REACTION_HISTORY_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct SavedReaction {
    schema_version: u8,
    actor: String,
    change: ReactionChange,
    received_at: u64,
}

pub struct LoadedReactions {
    pub book: ReactionBook,
    pub skipped_records: u64,
}

impl<R: Reply> HistoryStorage<R> {
    fn reactions_storage(&self, room_id: &str, create: bool) -> Result<Option<Self>> {
        ensure!(
            super::is_room_id(room_id),
            "Неверный идентификатор истории комнаты"
        );
        let directory = self.directory.join("Reactions");
        let metadata = match fs::symlink_metadata(&directory) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                fs::create_dir_all(&directory)?;
                fs::symlink_metadata(&directory)?
            }
            Err(error) => return Err(error.into()),
        };
        ensure!(
            metadata.is_dir() && !is_redirected(&metadata),
            "Папка истории реакций не должна быть ссылкой или точкой перенаправления"
        );
        let mut storage = Self::new(directory, self.valid_author);
        storage.generations = self.generations.clone();
        Ok(Some(storage))
    }

    pub fn append_reaction(
        &self,
        room_id: &str,
        actor: &str,
        change: &ReactionChange,
        received_at: u64,
    ) -> Result<()> {
        ensure!(
            change.is_valid_for(actor, self.valid_author),
            "Некорректная реакция"
        );
        let storage = self
            .reactions_storage(room_id, true)?
            .expect("Reaction directory was created");
        let path = storage.room_path(room_id)?;
        let mut bytes = serde_json::to_vec(&SavedReaction {
            schema_version: 1,
            actor: actor.to_owned(),
            change: change.clone(),
            received_at,
        })?;
        bytes.push(b'\n');
        let _exclusive_write = self
            .generations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure_regular_or_missing(&path)?;
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(&path)?;
        let length = file.metadata()?.len();
        let mut separator_needed = false;
        if length > 0 {
            file.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            file.read_exact(&mut last)?;
            separator_needed = last != *b"\n";
        }
        ensure!(
            length + bytes.len() as u64 + u64::from(separator_needed) <= MAX_REACTION_HISTORY_BYTES,
            "История реакций слишком велика; настройте срок хранения истории"
        );
        let write = if separator_needed {
            file.write_all(b"\n").and_then(|()| file.write_all(&bytes))
        } else {
            file.write_all(&bytes)
        };
        if let Err(error) = write {
            let _ = file.set_len(length);
            return Err(error.into());
        }
        Ok(())
    }

    pub fn load_reactions_matching(
        &self,
        room_id: &str,
        known: impl Fn(&MessageKey) -> bool,
    ) -> Result<LoadedReactions> {
        let mut loaded = LoadedReactions {
            book: ReactionBook::default(),
            skipped_records: 0,
        };
        let Some(storage) = self.reactions_storage(room_id, false)? else {
            return Ok(loaded);
        };
        let path = storage.room_path(room_id)?;
        ensure_regular_or_missing(&path)?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(loaded),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            file.metadata()?.len() <= MAX_REACTION_HISTORY_BYTES,
            "История реакций превышает поддерживаемый размер"
        );
        let mut reader = BufReader::new(file);
        loop {
            match read_record_line(&mut reader, &mut |_| Ok(()), None)? {
                RecordLine::End => break,
                RecordLine::Oversized => loaded.skipped_records += 1,
                RecordLine::Bytes(bytes) => {
                    if let Ok(header) = serde_json::from_slice::<serde_json::Value>(&bytes)
                        && header["schema_version"]
                            .as_u64()
                            .is_some_and(|version| version > 1)
                    {
                        anyhow::bail!("История реакций создана более новой версией Campfire");
                    }
                    let record =
                        serde_json::from_slice::<SavedReaction>(&bytes)
                            .ok()
                            .filter(|record| {
                                record.schema_version == 1
                                    && record.change.is_valid_for(&record.actor, self.valid_author)
                            });
                    if let Some(record) = record {
                        if known(&record.change.target) {
                            loaded
                                .book
                                .set(&record.actor, &record.change, self.valid_author)?;
                        }
                    } else {
                        loaded.skipped_records += 1;
                    }
                }
            }
        }
        Ok(loaded)
    }

    pub(super) fn prune_reactions(
        &self,
        room_id: &str,
        cutoff: u64,
        cancelled: &AtomicBool,
    ) -> Result<super::rewrite::RewriteKind> {
        use super::rewrite::{RecordChange, RewriteKind, rewrite_room};
        let Some(storage) = self.reactions_storage(room_id, false)? else {
            return Ok(RewriteKind::Unchanged);
        };
        let path = storage.room_path(room_id)?;
        if !path.try_exists()? {
            return Ok(RewriteKind::Unchanged);
        }
        let result = rewrite_room(
            &storage,
            room_id,
            cancelled,
            |bytes| {
                let record = serde_json::from_slice::<SavedReaction>(bytes)
                    .ok()
                    .filter(|record| record.schema_version == 1);
                Ok(
                    if record.is_some_and(|record| record.received_at < cutoff) {
                        RecordChange::Remove
                    } else {
                        RecordChange::Keep
                    },
                )
            },
            || {},
            || {},
        )?;
        Ok(result.kind)
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
