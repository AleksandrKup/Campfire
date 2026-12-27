use super::{
    ChatMessage, HistoryRecord, HistoryStorage, Reply, decode_record, ensure_regular_or_missing,
    records::{RecordLine, read_record_line},
};
use anyhow::Result;
use campfire_domain::chat::{channels::TextChannel, identity::MessageKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
};

mod checkpoint;
pub(super) use checkpoint::CheckpointCache;
#[cfg(feature = "test-support")]
pub(super) use checkpoint::test_support;

const RECENT_PER_CHANNEL: usize = 40;

#[derive(Clone, Deserialize, Serialize)]
/// Location of one room message, including pending rows without disk offsets.
pub struct Row {
    pub key: MessageKey,
    pub offset: Option<u64>,
    pub received_at: u64,
    pub deleted: bool,
}

#[derive(Clone, Default, Deserialize, Serialize)]
/// Per-channel timeline positions reconstructed from the portable journal.
pub struct Index {
    channels: [Vec<Row>; 3],
    #[serde(skip)]
    positions: HashMap<MessageKey, (TextChannel, usize)>,
}

fn slot(channel: TextChannel) -> usize {
    match channel {
        TextChannel::General => 0,
        TextChannel::Games => 1,
        TextChannel::Media => 2,
    }
}

impl Index {
    pub fn rows(&self, channel: TextChannel) -> &[Row] {
        &self.channels[slot(channel)]
    }

    pub fn location(&self, key: &MessageKey) -> Option<(TextChannel, usize)> {
        self.positions.get(key).copied()
    }

    pub fn row(&self, key: &MessageKey) -> Option<&Row> {
        let (channel, ordinal) = self.location(key)?;
        self.rows(channel).get(ordinal)
    }

    pub fn keys(&self) -> impl Iterator<Item = &MessageKey> {
        self.positions.keys()
    }

    pub fn add<R>(
        &mut self,
        message: &ChatMessage<R>,
        offset: Option<u64>,
        received_at: u64,
    ) -> bool {
        let key = MessageKey::from(message);
        let rows = &mut self.channels[slot(message.channel)];
        let Entry::Vacant(position) = self.positions.entry(key.clone()) else {
            return false;
        };
        position.insert((message.channel, rows.len()));
        rows.push(Row {
            key,
            offset,
            received_at,
            deleted: message.is_deleted(),
        });
        true
    }

    pub fn mark_deleted(&mut self, key: &MessageKey) {
        if let Some((channel, ordinal)) = self.location(key) {
            self.channels[slot(channel)][ordinal].deleted = true;
        }
    }

    fn rebuild_positions(&mut self) {
        self.positions.clear();
        self.positions
            .reserve(self.channels.iter().map(Vec::len).sum());
        for channel in TextChannel::ALL {
            for (ordinal, row) in self.channels[slot(channel)].iter().enumerate() {
                self.positions.insert(row.key.clone(), (channel, ordinal));
            }
        }
    }
}

/// The restored room index and a bounded tail of each channel.
pub struct Startup<R: Reply> {
    pub index: Index,
    pub recent: [VecDeque<HistoryRecord<R>>; 3],
}

impl<R: Reply> Default for Startup<R> {
    fn default() -> Self {
        Self {
            index: Index::default(),
            recent: Default::default(),
        }
    }
}

impl<R: Reply> HistoryStorage<R> {
    fn timeline_reader(&self, room: &str) -> Result<Option<BufReader<File>>> {
        let path = self.room_path(room)?;
        ensure_regular_or_missing(&path)?;
        match File::open(path) {
            Ok(file) => Ok(Some(BufReader::new(file))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn build_timeline(&self, room: &str) -> Result<Startup<R>> {
        // Snapshot queued messages before opening the file. A retry can commit
        // in the meantime, in which case the disk record takes precedence.
        let pending = self.pending_room_messages(room);
        let mut startup = Startup::default();
        let reader = match self.timeline_reader(room) {
            Ok(reader) => reader,
            Err(error) if pending.is_empty() => return Err(error),
            Err(error) => {
                eprintln!("history read while messages are pending: {error:#}");
                None
            }
        };
        if let Some(mut reader) = reader {
            let checkpoint = self.timeline_checkpoint(room, &mut reader)?;
            startup.index = checkpoint.index.clone();
            for channel in TextChannel::ALL {
                let rows = startup.index.rows(channel);
                for row in &rows[rows.len().saturating_sub(RECENT_PER_CHANNEL)..] {
                    if let Some(record) = read_row(&mut reader, row)? {
                        startup.recent[slot(channel)].push_back(record);
                    }
                }
            }
        }
        for record in pending {
            if startup
                .index
                .add(&record.message, None, record.received_at())
            {
                let recent = &mut startup.recent[slot(record.message.channel)];
                if recent.len() == RECENT_PER_CHANNEL {
                    recent.pop_front();
                }
                recent.push_back((*record).clone());
            }
        }
        Ok(startup)
    }

    pub fn timeline_rows(&self, room: &str, rows: &[Row]) -> Result<Vec<HistoryRecord<R>>> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let queued = self.pending_room_messages(room);
        let pending: HashMap<_, _> = queued
            .iter()
            .map(|record| {
                let message = &record.message;
                (
                    (message.author.as_str(), message.id.as_str()),
                    record.as_ref(),
                )
            })
            .collect();
        let mut reader = match self.timeline_reader(room) {
            Ok(reader) => reader,
            Err(error) if pending.is_empty() => return Err(error),
            Err(_) => None,
        };
        let mut checkpoint = None;
        let mut found = Vec::with_capacity(rows.len());
        for row in rows {
            if let Some(record) = pending.get(&(row.key.author(), row.key.id())) {
                found.push((**record).clone());
                continue;
            }
            let Some(reader) = &mut reader else { continue };
            let refreshed =
                checkpoint
                    .as_ref()
                    .and_then(|index: &std::sync::Arc<checkpoint::Checkpoint>| {
                        index.index.row(&row.key)
                    });
            if let Some(record) = read_row(reader, refreshed.unwrap_or(row))? {
                found.push(record);
                continue;
            }
            // Refresh once after a journal replacement or a delayed append,
            // then share the new offsets across subsequent viewport reads.
            if checkpoint.is_none() {
                let index = self.timeline_checkpoint(room, reader)?;
                if let Some(current) = index.index.row(&row.key)
                    && let Some(record) = read_row(reader, current)?
                {
                    found.push(record);
                }
                checkpoint = Some(index);
            }
        }
        Ok(found)
    }
}

fn read_row<R: Reply>(reader: &mut BufReader<File>, row: &Row) -> Result<Option<HistoryRecord<R>>> {
    let Some(offset) = row.offset else {
        return Ok(None);
    };
    reader.seek(SeekFrom::Start(offset))?;
    Ok(match read_record_line(reader, &mut |_| Ok(()), None)? {
        RecordLine::Bytes(bytes) => {
            decode_record(&bytes).filter(|record| row.key.matches(&record.message))
        }
        _ => None,
    })
}

impl Index {
    fn scan_tail<R: Reply>(
        &mut self,
        reader: &mut BufReader<File>,
        mut offset: u64,
        length: u64,
    ) -> Result<()> {
        reader.seek(SeekFrom::Start(offset))?;
        let mut reader = reader.take(length - offset);
        loop {
            let position = offset;
            match read_record_line(
                &mut reader,
                &mut |chunk| {
                    offset += chunk.len() as u64;
                    Ok(())
                },
                None,
            )? {
                RecordLine::Bytes(bytes) => {
                    offset += bytes.len() as u64;
                    if let Some(record) = decode_record::<R>(&bytes) {
                        self.add(&record.message, Some(position), record.received_at());
                    }
                }
                RecordLine::Oversized => {}
                RecordLine::End => return Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_index_keys_round_trip_and_keep_independent_authors() {
        let original = r#"{"channels":[[{"key":{"author":"one","id":"same"},"offset":0,"received_at":3,"deleted":false},{"key":{"author":"two","id":"same"},"offset":155,"received_at":4,"deleted":false}],[],[]]}"#;
        let mut checkpoint: Index = serde_json::from_str(original).unwrap();
        checkpoint.rebuild_positions();
        let mut session = checkpoint.clone();
        let first = MessageKey::from_parts("one", "same");
        let second = MessageKey::from_parts("two", "same");
        assert_eq!(session.row(&second).unwrap().offset, Some(155));
        session.mark_deleted(&first);
        assert!(session.row(&first).unwrap().deleted);
        assert!(!session.row(&second).unwrap().deleted);
        assert_eq!(serde_json::to_string(&checkpoint).unwrap(), original);
    }
}
