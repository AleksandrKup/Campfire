use super::{HistoryStorage, RecordLine, ensure_regular_or_missing, read_record_line};
use crate::chat::{
    MessageKey,
    reactions::{ReactionBook, ReactionChange},
};
use crate::platform_files::is_redirected;
use anyhow::{Result, ensure};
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

pub(crate) struct LoadedReactions {
    pub(crate) book: ReactionBook,
    pub(crate) skipped_records: u64,
}

impl HistoryStorage {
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
        let mut storage = Self::new(directory);
        storage.generations = self.generations.clone();
        Ok(Some(storage))
    }

    pub(crate) fn append_reaction(
        &self,
        room_id: &str,
        actor: &str,
        change: &ReactionChange,
        received_at: u64,
    ) -> Result<()> {
        ensure!(
            change.is_valid() && actor.len() <= 64 && actor.parse::<iroh::EndpointId>().is_ok(),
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
        if separator_needed {
            file.write_all(b"\n")?;
        }
        file.write_all(&bytes)?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn load_reactions(
        &self,
        room_id: &str,
        known: &std::collections::HashSet<MessageKey>,
    ) -> Result<LoadedReactions> {
        self.load_reactions_matching(room_id, |key| known.contains(key))
    }

    pub(crate) fn load_reactions_matching(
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
                                    && record.change.is_valid()
                                    && record.actor.len() <= 64
                                    && record.actor.parse::<iroh::EndpointId>().is_ok()
                            });
                    if let Some(record) = record {
                        if known(&record.change.target) {
                            loaded.book.set(&record.actor, &record.change)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::reactions::ReactionEmoji;
    use std::collections::HashSet;

    fn identity(byte: u8) -> String {
        iroh::SecretKey::from_bytes(&[byte; 32])
            .public()
            .to_string()
    }
    fn fixture() -> (HistoryStorage, String, ReactionChange) {
        let directory = crate::storage::DataPaths::initialize()
            .unwrap()
            .chats
            .join(format!(
                "reaction-test-{}",
                crate::networking::room::random_id()
            ));
        fs::create_dir_all(&directory).unwrap();
        let target = serde_json::from_value(
            serde_json::json!({"author":identity(1),"id":"same-message-id"}),
        )
        .unwrap();
        (
            HistoryStorage::new(directory),
            "a".repeat(64),
            ReactionChange {
                target,
                emoji: ReactionEmoji::Fire,
                enabled: true,
            },
        )
    }

    #[test]
    fn reload_preserves_actor_sets_removals_and_author_scoped_message_ids() {
        let (storage, room, mut change) = fixture();
        storage
            .append_reaction(&room, &identity(2), &change, 100)
            .unwrap();
        storage
            .append_reaction(&room, &identity(2), &change, 101)
            .unwrap();
        storage
            .append_reaction(&room, &identity(3), &change, 102)
            .unwrap();
        let other_target = serde_json::from_value(
            serde_json::json!({"author":identity(4),"id":"same-message-id"}),
        )
        .unwrap();
        let other = ReactionChange {
            target: other_target,
            ..change.clone()
        };
        storage
            .append_reaction(&room, &identity(2), &other, 103)
            .unwrap();
        change.enabled = false;
        storage
            .append_reaction(&room, &identity(2), &change, 104)
            .unwrap();
        let known = HashSet::from([change.target.clone(), other.target.clone()]);
        let loaded = storage.load_reactions(&room, &known).unwrap();
        assert_eq!(loaded.skipped_records, 0);
        assert_eq!(
            loaded.book.actors(&change.target, change.emoji).unwrap(),
            &HashSet::from([identity(3)])
        );
        assert!(
            loaded
                .book
                .contains(&other.target, other.emoji, &identity(2))
        );
        assert!(
            storage
                .load_reactions(&room, &HashSet::new())
                .unwrap()
                .book
                .actors(&change.target, change.emoji)
                .is_none()
        );
    }

    #[test]
    fn unknown_schema_is_read_only_and_corrupt_tail_does_not_swallow_new_events() {
        let (storage, room, change) = fixture();
        storage
            .append_reaction(&room, &identity(2), &change, 100)
            .unwrap();
        let path = storage
            .directory
            .join("Reactions")
            .join(format!("{room}.jsonl"));
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"interrupted")
            .unwrap();
        storage
            .append_reaction(&room, &identity(3), &change, 101)
            .unwrap();
        let known = HashSet::from([change.target.clone()]);
        let loaded = storage.load_reactions(&room, &known).unwrap();
        assert_eq!(loaded.skipped_records, 1);
        assert_eq!(
            loaded
                .book
                .actors(&change.target, change.emoji)
                .unwrap()
                .len(),
            2
        );
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"schema_version\":2,\"future\":true}\n")
            .unwrap();
        let before = fs::read(&path).unwrap();
        assert!(storage.load_reactions(&room, &known).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn retention_preserves_new_events_unknown_records_and_cancellation() {
        let (storage, room, change) = fixture();
        storage
            .append_reaction(&room, &identity(2), &change, 10)
            .unwrap();
        storage
            .append_reaction(&room, &identity(3), &change, 100)
            .unwrap();
        let path = storage
            .directory
            .join("Reactions")
            .join(format!("{room}.jsonl"));
        let unknown = b"{\"schema_version\":9,\"received_at\":1}\n";
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(unknown)
            .unwrap();
        let before = fs::read(&path).unwrap();
        assert!(
            storage
                .prune_reactions(&room, 50, &AtomicBool::new(true))
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(matches!(
            storage
                .prune_reactions(&room, 50, &AtomicBool::new(false))
                .unwrap(),
            super::super::rewrite::RewriteKind::Committed
        ));
        let bytes = fs::read(&path).unwrap();
        assert!(bytes.ends_with(unknown));
        let records: Vec<SavedReaction> = bytes
            .split(|byte| *byte == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].actor, identity(3));
        assert_eq!(records[0].received_at, 100);
    }

    #[test]
    fn invalid_room_does_not_create_a_reaction_directory() {
        let (storage, _, change) = fixture();
        assert!(
            storage
                .append_reaction("../escape", &identity(2), &change, 100)
                .is_err()
        );
        assert!(!storage.directory.join("Reactions").exists());
        assert!(
            storage
                .load_reactions("../escape", &HashSet::new())
                .is_err()
        );
    }
}
