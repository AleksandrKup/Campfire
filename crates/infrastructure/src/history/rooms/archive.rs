use super::{ChatMessage, HistoryStorage, Reply, is_room_id};
use campfire_application::history::archive::{ArchiveReadError, ArchiveSearch};
use campfire_domain::chat::{MAX_CHAT_MESSAGE_BYTES, identity::MessageKey};
use std::{
    cmp::Ordering,
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
};

const PAGE_SIZE: usize = 50;
const MAX_LINE_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
/// Stable cursor ordered by the timestamp, room identity and journal offset.
pub struct ArchiveKey {
    timestamp: u64,
    room_id: String,
    offset: u64,
}

#[derive(Clone)]
/// A matched message loaded from the saved room journal.
pub struct ArchiveHit<R: Reply> {
    pub key: ArchiveKey,
    pub room_name: String,
    pub message: ChatMessage<R>,
}

impl<R: Reply> ArchiveHit<R> {
    pub fn room_id(&self) -> &str {
        &self.key.room_id
    }
}

impl<R: Reply> PartialEq for ArchiveHit<R> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl<R: Reply> Eq for ArchiveHit<R> {}
impl<R: Reply> PartialOrd for ArchiveHit<R> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl<R: Reply> Ord for ArchiveHit<R> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key.cmp(&other.key)
    }
}

/// A bounded page of archive matches and diagnostics for the scan.
pub struct ArchivePage<R: Reply> {
    pub hits: Vec<ArchiveHit<R>>,
    pub total: u64,
    pub has_older: bool,
    pub skipped_lines: u64,
    pub unavailable_files: u64,
}

#[derive(Default)]
/// Match locations retained between pages without keeping the message bodies.
pub struct SearchMatches {
    locations: Vec<(ArchiveKey, MessageKey)>,
    skipped_lines: u64,
    unavailable_files: u64,
}

impl SearchMatches {
    fn page<R: Reply>(
        &self,
        directory: &Path,
        names: &HashMap<String, String>,
        before: Option<&ArchiveKey>,
        cancelled: &AtomicBool,
    ) -> Result<ArchivePage<R>, ArchiveReadError> {
        let start = before.map_or(0, |key| {
            self.locations
                .partition_point(|(candidate, _)| candidate >= key)
        });
        let end = (start + PAGE_SIZE).min(self.locations.len());
        let mut files = HashMap::new();
        let mut hits = Vec::with_capacity(end - start);
        for (key, identity) in &self.locations[start..end] {
            if cancelled.load(AtomicOrdering::Relaxed) {
                return Err(ArchiveReadError::Cancelled);
            }
            let reader = match files.entry(key.room_id.as_str()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(open_room(directory, &key.room_id)?)
                }
            };
            let changed = ArchiveReadError::ArchiveChanged;
            reader
                .seek(SeekFrom::Start(key.offset))
                .map_err(|_| changed)?;
            let mut bytes = Vec::new();
            let (_, oversized) = read_record(reader, &mut bytes, cancelled).map_err(|_| changed)?;
            let message = (!oversized)
                .then(|| decode_message(&bytes))
                .flatten()
                .filter(|message| identity.matches(message) && message.timestamp == key.timestamp)
                .ok_or(changed)?;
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
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    ArchiveReadError::Cancelled,
                ));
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

fn decode_message<R: Reply>(bytes: &[u8]) -> Option<ChatMessage<R>> {
    let message: ChatMessage<R> = serde_json::from_slice(bytes).ok()?;
    if message.is_deleted()
        || message.validate_revision().is_err()
        || message.id.is_empty()
        || message.id.len() > 64
        || message.author.len() > 128
        || message.name.chars().take(41).count() > 40
        || message.text.len() > MAX_CHAT_MESSAGE_BYTES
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

#[cfg(feature = "test-support")]
fn scan<R: Reply>(
    directory: &Path,
    names: &HashMap<String, String>,
    predicate: &dyn Fn(&ChatMessage<R>) -> bool,
    before: Option<&ArchiveKey>,
    cancelled: &AtomicBool,
    only_room: Option<&str>,
) -> Result<ArchivePage<R>, ArchiveReadError> {
    find_matches(directory, predicate, cancelled, only_room)?
        .page(directory, names, before, cancelled)
}

fn find_matches<R: Reply>(
    directory: &Path,
    predicate: &dyn Fn(&ChatMessage<R>) -> bool,
    cancelled: &AtomicBool,
    only_room: Option<&str>,
) -> Result<SearchMatches, ArchiveReadError> {
    let entries = fs::read_dir(directory).map_err(|_| ArchiveReadError::DirectoryUnavailable)?;
    let mut matches = SearchMatches::default();
    for entry in entries {
        if cancelled.load(AtomicOrdering::Relaxed) {
            return Err(ArchiveReadError::Cancelled);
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
            || !is_room_id(room_id)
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
                return Err(ArchiveReadError::Cancelled);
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
            if !predicate(&message) {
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

fn open_room(directory: &Path, room_id: &str) -> Result<BufReader<File>, ArchiveReadError> {
    if !is_room_id(room_id) {
        return Err(ArchiveReadError::RoomUnavailable);
    }
    let path = directory.join(format!("{room_id}.jsonl"));
    if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_file()) {
        return Err(ArchiveReadError::RoomUnavailable);
    }
    File::open(path)
        .map(BufReader::new)
        .map_err(|_| ArchiveReadError::RoomUnavailable)
}

fn context<R: Reply>(
    directory: &Path,
    hit: &ArchiveHit<R>,
    cancelled: &AtomicBool,
) -> Result<Vec<ChatMessage<R>>, ArchiveReadError> {
    let mut reader = open_room(directory, hit.room_id())?;
    let (mut bytes, mut preceding, mut result) = (Vec::new(), VecDeque::new(), Vec::new());
    let mut offset = 0u64;
    let mut found = false;
    let mut following = 0;
    loop {
        if cancelled.load(AtomicOrdering::Relaxed) {
            return Err(ArchiveReadError::Cancelled);
        }
        let (consumed, oversized) = read_record(&mut reader, &mut bytes, cancelled)
            .map_err(|_| ArchiveReadError::RecordUnreadable)?;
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
                return Err(ArchiveReadError::ArchiveChanged);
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
        return Err(ArchiveReadError::MissingMessage);
    }
    Ok(result)
}

impl<R: Reply> ArchiveSearch for HistoryStorage<R> {
    type Message = ChatMessage<R>;
    type Matches = SearchMatches;
    type Cursor = ArchiveKey;
    type Page = ArchivePage<R>;
    type Hit = ArchiveHit<R>;

    fn find_archive_matches(
        &self,
        predicate: &dyn Fn(&ChatMessage<R>) -> bool,
        cancelled: &AtomicBool,
        only_room: Option<&str>,
    ) -> Result<SearchMatches, ArchiveReadError> {
        find_matches(&self.directory, predicate, cancelled, only_room)
    }

    fn archive_page(
        &self,
        matches: &SearchMatches,
        names: &HashMap<String, String>,
        before: Option<&ArchiveKey>,
        cancelled: &AtomicBool,
    ) -> Result<ArchivePage<R>, ArchiveReadError> {
        matches.page(&self.directory, names, before, cancelled)
    }

    fn archive_context(
        &self,
        hit: &ArchiveHit<R>,
        cancelled: &AtomicBool,
    ) -> Result<Vec<ChatMessage<R>>, ArchiveReadError> {
        context(&self.directory, hit, cancelled)
    }
}

#[cfg(feature = "test-support")]
pub(super) mod test_support {
    use super::*;
    use campfire_domain::chat::channels::TextChannel;
    use std::io::Write;

    type TestReply = serde_json::Value;

    pub fn searches_all_files_with_stable_pagination_context_and_bounded_corrupt_records(
        fixtures: &Path,
    ) {
        let directory = fixtures.join(format!("all-history-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory).unwrap();
        let rooms = ["a".repeat(64), "b".repeat(64)];
        let mut names = HashMap::new();
        for (room_index, room_id) in rooms.iter().enumerate() {
            names.insert(room_id.clone(), format!("Комната {room_index}"));
            let mut file = File::create(directory.join(format!("{room_id}.jsonl"))).unwrap();
            for index in 0..65 {
                let message = ChatMessage::<TestReply> {
                    attachments: Vec::new(),
                    image_previews: Default::default(),
                    channel: TextChannel::General,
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
        let predicate = |message: &ChatMessage<TestReply>| {
            message.text.to_lowercase().contains("ёжик")
                && message.name.to_lowercase().contains("алис")
        };
        let matches = find_matches(&directory, &predicate, &cancelled, None).unwrap();
        let first = matches
            .page::<TestReply>(&directory, &names, None, &cancelled)
            .unwrap();
        assert_eq!(first.total, 130);
        assert_eq!(first.hits.len(), 50);
        assert!(first.has_older);
        assert_eq!(first.skipped_lines, 2);
        assert_eq!(first.hits[0].message.id, "message-64");
        let scoped = scan(
            &directory,
            &names,
            &predicate,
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
            .page::<TestReply>(
                &directory,
                &names,
                Some(&first.hits.last().unwrap().key),
                &cancelled,
            )
            .unwrap();
        let third = matches
            .page::<TestReply>(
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
        assert!(scan(&directory, &names, &predicate, None, &cancelled, None).is_err());
        fs::remove_dir_all(directory).unwrap();
    }
}
