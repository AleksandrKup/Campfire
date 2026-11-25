use super::super::Query;
use crate::{chat::MessageKey, networking::room::ChatMessage};
use std::{
    cmp::Ordering,
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
};

pub(super) const PAGE_SIZE: usize = 50;
const MAX_LINE_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ArchiveKey {
    timestamp: u64,
    room_id: String,
    offset: u64,
}

#[derive(Clone)]
pub(super) struct ArchiveHit {
    pub(super) key: ArchiveKey,
    pub(super) room_name: String,
    pub(super) message: ChatMessage,
}

impl ArchiveHit {
    pub(super) fn room_id(&self) -> &str {
        &self.key.room_id
    }
}

impl PartialEq for ArchiveHit {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl Eq for ArchiveHit {}
impl PartialOrd for ArchiveHit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ArchiveHit {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key.cmp(&other.key)
    }
}

pub(super) struct ArchivePage {
    pub(super) hits: Vec<ArchiveHit>,
    pub(super) total: u64,
    pub(super) has_older: bool,
    pub(super) skipped_lines: u64,
    pub(super) unavailable_files: u64,
}

#[derive(Default)]
pub(super) struct SearchMatches {
    locations: Vec<(ArchiveKey, MessageKey)>,
    skipped_lines: u64,
    unavailable_files: u64,
}

impl SearchMatches {
    pub(super) fn page(
        &self,
        directory: &Path,
        names: &HashMap<String, String>,
        before: Option<&ArchiveKey>,
        cancelled: &AtomicBool,
    ) -> Result<ArchivePage, String> {
        let start = before.map_or(0, |key| {
            self.locations
                .partition_point(|(candidate, _)| candidate >= key)
        });
        let end = (start + PAGE_SIZE).min(self.locations.len());
        let mut files = HashMap::new();
        let mut hits = Vec::with_capacity(end - start);
        for (key, identity) in &self.locations[start..end] {
            if cancelled.load(AtomicOrdering::Relaxed) {
                return Err("Поиск отменён".into());
            }
            let reader = match files.entry(key.room_id.as_str()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(open_room(directory, &key.room_id)?)
                }
            };
            let changed = || "История изменилась. Обновите поиск".to_owned();
            reader
                .seek(SeekFrom::Start(key.offset))
                .map_err(|_| changed())?;
            let mut bytes = Vec::new();
            let (_, oversized) =
                read_record(reader, &mut bytes, cancelled).map_err(|_| changed())?;
            let message = (!oversized)
                .then(|| decode_message(&bytes))
                .flatten()
                .filter(|message| identity.matches(message) && message.timestamp == key.timestamp)
                .ok_or_else(changed)?;
            let room_name = names.get(&key.room_id).map_or_else(
                || "Сохранённая комната".into(),
                |name| name.chars().take(80).collect(),
            );
            hits.push(ArchiveHit {
                key: key.clone(),
                room_name,
                message,
            });
        }
        Ok(ArchivePage {
            hits,
            total: self.locations.len() as u64,
            has_older: end < self.locations.len(),
            skipped_lines: self.skipped_lines,
            unavailable_files: self.unavailable_files,
        })
    }
}

fn valid_room_id(room_id: &str) -> bool {
    room_id.len() == 64
        && room_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Read at most one bounded record. Oversized lines are drained without storing
/// them, keeping memory bounded even when a local history file is damaged.
fn read_record(
    reader: &mut impl BufRead,
    bytes: &mut Vec<u8>,
    cancelled: &AtomicBool,
) -> io::Result<(u64, bool)> {
    bytes.clear();
    let mut consumed = reader
        .by_ref()
        .take(MAX_LINE_BYTES + 1)
        .read_until(b'\n', bytes)? as u64;
    let oversized = consumed > MAX_LINE_BYTES;
    if oversized && bytes.last() != Some(&b'\n') {
        loop {
            if cancelled.load(AtomicOrdering::Relaxed) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Поиск отменён"));
            }
            let (length, complete) = {
                let buffered = reader.fill_buf()?;
                if buffered.is_empty() {
                    break;
                }
                match buffered.iter().position(|byte| *byte == b'\n') {
                    Some(end) => (end + 1, true),
                    None => (buffered.len(), false),
                }
            };
            reader.consume(length);
            consumed = consumed.saturating_add(length as u64);
            if complete {
                break;
            }
        }
    }
    Ok((consumed, oversized))
}

fn decode_message(bytes: &[u8]) -> Option<ChatMessage> {
    let message: ChatMessage = serde_json::from_slice(bytes).ok()?;
    if message.is_deleted()
        || message.validate_revision().is_err()
        || message.id.is_empty()
        || message.id.len() > 64
        || message.author.len() > 128
        || message.name.chars().take(41).count() > 40
        || message.text.len() > crate::networking::room::MAX_CHAT_MESSAGE_BYTES
        || !message.valid_files()
        || message
            .media
            .as_ref()
            .is_some_and(|media| !media.has_valid_metadata())
    {
        return None;
    }
    Some(message)
}

#[cfg(test)]
pub(super) fn scan(
    directory: &Path,
    names: &HashMap<String, String>,
    query: &Query,
    before: Option<&ArchiveKey>,
    cancelled: &AtomicBool,
    only_room: Option<&str>,
) -> Result<ArchivePage, String> {
    find_matches(directory, query, cancelled, only_room)?.page(directory, names, before, cancelled)
}

pub(super) fn find_matches(
    directory: &Path,
    query: &Query,
    cancelled: &AtomicBool,
    only_room: Option<&str>,
) -> Result<SearchMatches, String> {
    let predicate = query.predicate(jiff::tz::TimeZone::system())?;
    let entries =
        fs::read_dir(directory).map_err(|_| "Не удалось прочитать папку истории".to_owned())?;
    let mut matches = SearchMatches::default();
    for entry in entries {
        if cancelled.load(AtomicOrdering::Relaxed) {
            return Err("Поиск отменён".into());
        }
        let Ok(entry) = entry else {
            matches.unavailable_files += 1;
            continue;
        };
        let path = entry.path();
        let Some(room_id) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl")
            || !valid_room_id(room_id)
            || only_room.is_some_and(|selected| selected != room_id)
        {
            continue;
        }
        // Do not follow a history-file symlink outside DataCampfire.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(file) = File::open(&path) else {
            matches.unavailable_files += 1;
            continue;
        };
        let mut reader = BufReader::new(file);
        let mut bytes = Vec::new();
        let mut offset = 0u64;
        loop {
            if cancelled.load(AtomicOrdering::Relaxed) {
                return Err("Поиск отменён".into());
            }
            let (consumed, oversized) = match read_record(&mut reader, &mut bytes, cancelled) {
                Ok(record) => record,
                Err(_) => {
                    matches.unavailable_files += 1;
                    break;
                }
            };
            if consumed == 0 {
                break;
            }
            let record_offset = offset;
            offset = offset.saturating_add(consumed);
            if oversized {
                matches.skipped_lines += 1;
                continue;
            }
            let Some(message) = decode_message(&bytes) else {
                matches.skipped_lines += 1;
                continue;
            };
            if !predicate.matches(&message) {
                continue;
            }
            let key = ArchiveKey {
                timestamp: message.timestamp,
                room_id: room_id.to_owned(),
                offset: record_offset,
            };
            matches.locations.push((key, MessageKey::from(&message)));
        }
    }
    matches
        .locations
        .sort_unstable_by(|(left, _), (right, _)| right.cmp(left));
    Ok(matches)
}

fn open_room(directory: &Path, room_id: &str) -> Result<BufReader<File>, String> {
    if !valid_room_id(room_id) {
        return Err("История недоступна".into());
    }
    let path = directory.join(format!("{room_id}.jsonl"));
    if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_file()) {
        return Err("История недоступна".into());
    }
    File::open(path)
        .map(BufReader::new)
        .map_err(|_| "История недоступна".to_owned())
}

pub(super) fn context(
    directory: &Path,
    hit: &ArchiveHit,
    cancelled: &AtomicBool,
) -> Result<Vec<ChatMessage>, String> {
    let mut reader = open_room(directory, hit.room_id())?;
    let (mut bytes, mut preceding, mut result) = (Vec::new(), VecDeque::new(), Vec::new());
    let mut offset = 0u64;
    let mut found = false;
    let mut following = 0;
    loop {
        if cancelled.load(AtomicOrdering::Relaxed) {
            return Err("Поиск отменён".into());
        }
        let (consumed, oversized) = read_record(&mut reader, &mut bytes, cancelled)
            .map_err(|_| "Не удалось прочитать сообщение".to_owned())?;
        if consumed == 0 {
            break;
        }
        let record_offset = offset;
        offset = offset.saturating_add(consumed);
        if oversized {
            continue;
        }
        let Some(message) = decode_message(&bytes) else {
            continue;
        };
        if record_offset == hit.key.offset {
            if message.id != hit.message.id
                || message.author != hit.message.author
                || message.timestamp != hit.key.timestamp
            {
                return Err("История изменилась. Обновите поиск".into());
            }
            result.extend(preceding.drain(..));
            result.push(message);
            found = true;
        } else if found {
            result.push(message);
            following += 1;
            if following == 3 {
                break;
            }
        } else {
            if preceding.len() == 3 {
                preceding.pop_front();
            }
            preceding.push_back(message);
        }
    }
    if !found {
        return Err("Сообщение больше недоступно. Обновите поиск".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn searches_all_files_with_stable_pagination_context_and_bounded_corrupt_records() {
        let directory = crate::storage::test_fixture_root()
            .join(format!("all-history-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory).unwrap();
        let rooms = ["a".repeat(64), "b".repeat(64)];
        let mut names = HashMap::new();
        for (room_index, room_id) in rooms.iter().enumerate() {
            names.insert(room_id.clone(), format!("Комната {room_index}"));
            let mut file = File::create(directory.join(format!("{room_id}.jsonl"))).unwrap();
            for index in 0..65 {
                let message = ChatMessage {
                    attachments: Vec::new(),
                    image_previews: Default::default(),
                    channel: crate::chat::channels::TextChannel::General,
                    revision: None,
                    id: format!("message-{index}"),
                    author: "author".into(),
                    name: "Алиса".into(),
                    text: format!("Ёжик сообщение {index}"),
                    timestamp: 1000 + index,
                    attachment: None,
                    media: None,
                    reply_to: None,
                };
                serde_json::to_writer(&mut file, &message).unwrap();
                file.write_all(b"\n").unwrap();
            }
        }
        let mut corrupt =
            File::create(directory.join(format!("{}.jsonl", "c".repeat(64)))).unwrap();
        corrupt.write_all(b"broken-json\n").unwrap();
        corrupt
            .write_all(&vec![b'x'; MAX_LINE_BYTES as usize + 20])
            .unwrap();
        corrupt.write_all(b"\n").unwrap();
        drop(corrupt);
        let cancelled = AtomicBool::new(false);
        let query = Query {
            text: "ёжик".into(),
            author: "АЛИС".into(),
            ..Default::default()
        };
        let matches = find_matches(&directory, &query, &cancelled, None).unwrap();
        let first = matches.page(&directory, &names, None, &cancelled).unwrap();
        assert_eq!(first.total, 130);
        assert_eq!(first.hits.len(), 50);
        assert!(first.has_older);
        assert_eq!(first.skipped_lines, 2);
        assert_eq!(first.hits[0].message.id, "message-64");
        let scoped = scan(
            &directory,
            &names,
            &query,
            None,
            &cancelled,
            Some(first.hits[0].room_id()),
        )
        .unwrap();
        assert_eq!(scoped.total, 65);
        assert!(
            scoped
                .hits
                .iter()
                .all(|hit| hit.room_id() == first.hits[0].room_id())
        );
        let second = matches
            .page(
                &directory,
                &names,
                Some(&first.hits.last().unwrap().key),
                &cancelled,
            )
            .unwrap();
        let third = matches
            .page(
                &directory,
                &names,
                Some(&second.hits.last().unwrap().key),
                &cancelled,
            )
            .unwrap();
        assert_eq!(third.hits.len(), 30);
        assert!(!third.has_older);
        let keys: std::collections::BTreeSet<_> = first
            .hits
            .iter()
            .chain(&second.hits)
            .chain(&third.hits)
            .map(|hit| hit.key.clone())
            .collect();
        assert_eq!(keys.len(), 130);
        let messages = context(&directory, &second.hits[5], &cancelled).unwrap();
        assert_eq!(messages.len(), 7);
        assert_eq!(messages[3].id, second.hits[5].message.id);
        cancelled.store(true, AtomicOrdering::Relaxed);
        assert!(scan(&directory, &names, &query, None, &cancelled, None).is_err());
        fs::remove_dir_all(directory).unwrap();
    }
}
