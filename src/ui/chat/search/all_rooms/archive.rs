use super::super::Query;
use crate::networking::room::ChatMessage;
use std::{
    cmp::{Ordering, Reverse},
    collections::{BinaryHeap, HashMap, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read},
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
        || message
            .attachment
            .as_ref()
            .is_some_and(|attachment| attachment.name.len() > 1024)
        || message
            .media
            .as_ref()
            .is_some_and(|media| !media.has_valid_metadata())
    {
        return None;
    }
    Some(message)
}

pub(super) fn scan(
    directory: &Path,
    names: &HashMap<String, String>,
    query: &Query,
    before: Option<&ArchiveKey>,
    cancelled: &AtomicBool,
) -> Result<ArchivePage, String> {
    let predicate = query.predicate(jiff::tz::TimeZone::system())?;
    let entries =
        fs::read_dir(directory).map_err(|_| "Не удалось прочитать папку истории".to_owned())?;
    let mut newest_matches: BinaryHeap<Reverse<ArchiveHit>> = BinaryHeap::new();
    let (mut total, mut eligible_matches, mut skipped_lines, mut unavailable_files) =
        (0u64, 0u64, 0u64, 0u64);
    for entry in entries {
        if cancelled.load(AtomicOrdering::Relaxed) {
            return Err("Поиск отменён".into());
        }
        let Ok(entry) = entry else {
            unavailable_files += 1;
            continue;
        };
        let path = entry.path();
        let Some(room_id) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        if path.extension().and_then(|extension| extension.to_str()) != Some("jsonl")
            || !valid_room_id(room_id)
        {
            continue;
        }
        // Do not follow a history-file symlink outside DataCampfire.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(file) = File::open(&path) else {
            unavailable_files += 1;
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
                    unavailable_files += 1;
                    break;
                }
            };
            if consumed == 0 {
                break;
            }
            let record_offset = offset;
            offset = offset.saturating_add(consumed);
            if oversized {
                skipped_lines += 1;
                continue;
            }
            let Some(message) = decode_message(&bytes) else {
                skipped_lines += 1;
                continue;
            };
            if !predicate.matches(&message) {
                continue;
            }
            total = total.saturating_add(1);
            let key = ArchiveKey {
                timestamp: message.timestamp,
                room_id: room_id.to_owned(),
                offset: record_offset,
            };
            if before.is_some_and(|before| key >= *before) {
                continue;
            }
            eligible_matches = eligible_matches.saturating_add(1);
            if newest_matches.len() == PAGE_SIZE
                && newest_matches
                    .peek()
                    .is_some_and(|oldest| key <= oldest.0.key)
            {
                continue;
            }
            let room_name = names.get(room_id).map_or_else(
                || "Сохранённая комната".into(),
                |name| name.chars().take(80).collect(),
            );
            if newest_matches.len() == PAGE_SIZE {
                newest_matches.pop();
            }
            newest_matches.push(Reverse(ArchiveHit {
                key,
                room_name,
                message,
            }));
        }
    }
    Ok(ArchivePage {
        hits: newest_matches
            .into_sorted_vec()
            .into_iter()
            .map(|Reverse(hit)| hit)
            .collect(),
        total,
        has_older: eligible_matches > PAGE_SIZE as u64,
        skipped_lines,
        unavailable_files,
    })
}

pub(super) fn context(
    directory: &Path,
    hit: &ArchiveHit,
    cancelled: &AtomicBool,
) -> Result<Vec<ChatMessage>, String> {
    if !valid_room_id(hit.room_id()) {
        return Err("История недоступна".into());
    }
    let path = directory.join(format!("{}.jsonl", hit.room_id()));
    if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_file()) {
        return Err("История недоступна".into());
    }
    let file = File::open(path).map_err(|_| "История недоступна".to_owned())?;
    let mut reader = BufReader::new(file);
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
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("all-history-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory).unwrap();
        let rooms = ["a".repeat(64), "b".repeat(64)];
        let mut names = HashMap::new();
        for (room_index, room_id) in rooms.iter().enumerate() {
            names.insert(room_id.clone(), format!("Комната {room_index}"));
            let mut file = File::create(directory.join(format!("{room_id}.jsonl"))).unwrap();
            for index in 0..65 {
                let message = ChatMessage {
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
        let first = scan(&directory, &names, &query, None, &cancelled).unwrap();
        assert_eq!(first.total, 130);
        assert_eq!(first.hits.len(), 50);
        assert!(first.has_older);
        assert_eq!(first.skipped_lines, 2);
        assert_eq!(first.hits[0].message.id, "message-64");
        let second = scan(
            &directory,
            &names,
            &query,
            Some(&first.hits.last().unwrap().key),
            &cancelled,
        )
        .unwrap();
        let third = scan(
            &directory,
            &names,
            &query,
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
        assert!(scan(&directory, &names, &query, None, &cancelled).is_err());
        fs::remove_dir_all(directory).unwrap();
    }
}
