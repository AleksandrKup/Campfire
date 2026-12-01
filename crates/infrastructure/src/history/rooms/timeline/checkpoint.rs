use super::{HistoryStorage, Index, Reply};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::{Arc, Mutex},
    time::SystemTime,
};

#[derive(Default)]
pub(in crate::history::rooms) struct CheckpointCache(Mutex<Option<(String, Arc<Checkpoint>)>>);

#[derive(Deserialize, Serialize)]
pub(super) struct Checkpoint {
    file: [u64; 3],
    length: u64,
    modified: SystemTime,
    fingerprint: [u8; 32],
    #[cfg(feature = "test-support")]
    #[serde(skip)]
    scan_start: u64,
    pub(super) index: Index,
}

impl<R: Reply> HistoryStorage<R> {
    pub(super) fn timeline_checkpoint(
        &self,
        room: &str,
        reader: &mut BufReader<File>,
    ) -> Result<Arc<Checkpoint>> {
        let path = self.room_path(room)?.with_extension("timeline-v1");
        let metadata = reader.get_ref().metadata()?;
        let length = metadata.len();
        let modified = metadata.modified()?;
        let file = file_identity(reader.get_ref())?;
        let cached = self
            .timeline_cache
            .0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(cached_room, _)| cached_room == room)
            .map(|(_, checkpoint)| checkpoint.clone())
            .or_else(|| load(&path).map(Arc::new));
        let reusable = cached.filter(|checkpoint| {
            checkpoint.file == file
                && (checkpoint.length < length
                    || (checkpoint.length == length && checkpoint.modified == modified))
                && fingerprint(reader, checkpoint.length)
                    .is_ok_and(|(digest, complete)| complete && digest == checkpoint.fingerprint)
        });
        if let Some(checkpoint) = reusable
            .as_ref()
            .filter(|checkpoint| checkpoint.length == length)
        {
            self.remember_checkpoint(room, checkpoint.clone());
            return Ok(checkpoint.clone());
        }
        let (mut index, start) = reusable.map_or_else(
            || (Index::default(), 0),
            |checkpoint| (checkpoint.index.clone(), checkpoint.length),
        );
        index.scan_tail::<R>(reader, start, length)?;
        let (fingerprint, complete) = fingerprint(reader, length)?;
        let checkpoint = Arc::new(Checkpoint {
            file,
            length,
            modified,
            fingerprint,
            #[cfg(feature = "test-support")]
            scan_start: start,
            index,
        });
        if complete {
            if let Ok(bytes) = serde_json::to_vec(&*checkpoint)
                && let Err(error) = crate::storage::write_atomically(&path, &bytes)
            {
                eprintln!("history index: {error:#}");
            }
            self.remember_checkpoint(room, checkpoint.clone());
        }
        Ok(checkpoint)
    }

    fn remember_checkpoint(&self, room: &str, checkpoint: Arc<Checkpoint>) {
        *self.timeline_cache.0.lock().unwrap() = Some((room.to_owned(), checkpoint));
    }
}

fn load(path: &Path) -> Option<Checkpoint> {
    if !fs::symlink_metadata(path).ok()?.file_type().is_file() {
        return None;
    }
    let mut checkpoint: Checkpoint =
        serde_json::from_reader(BufReader::new(File::open(path).ok()?)).ok()?;
    checkpoint.index.rebuild_positions();
    Some(checkpoint)
}

fn fingerprint(reader: &mut BufReader<File>, length: u64) -> Result<([u8; 32], bool)> {
    let mut digest = Sha256::new();
    let mut sample = [0; 4096];
    let sample_length = length.min(sample.len() as u64) as usize;
    let sample = &mut sample[..sample_length];
    reader.seek(SeekFrom::Start(0))?;
    reader.read_exact(sample)?;
    digest.update(&*sample);
    reader.seek(SeekFrom::Start(length - sample_length as u64))?;
    reader.read_exact(sample)?;
    digest.update(&*sample);
    Ok((
        digest.finalize().into(),
        sample.last().is_none_or(|byte| *byte == b'\n'),
    ))
}

#[cfg(windows)]
fn file_identity(file: &File) -> Result<[u64; 3]> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }?;
    let pair = |high, low| (u64::from(high) << 32) | u64::from(low);
    Ok([
        info.dwVolumeSerialNumber.into(),
        pair(info.nFileIndexHigh, info.nFileIndexLow),
        pair(
            info.ftCreationTime.dwHighDateTime,
            info.ftCreationTime.dwLowDateTime,
        ),
    ])
}

#[cfg(target_os = "linux")]
fn file_identity(file: &File) -> Result<[u64; 3]> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok([metadata.dev(), metadata.ino(), 0])
}

#[cfg(feature = "test-support")]
pub(in crate::history::rooms) mod test_support {
    use super::*;
    use campfire_domain::chat::{ChatMessage, channels::TextChannel};

    type TestReply = serde_json::Value;

    pub fn persisted_history_checkpoint_reads_only_appended_tail_and_refreshes_after_rewrite(
        fixtures: &Path,
    ) {
        let directory = fixtures.join(format!("checkpoint-chat-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory).unwrap();
        let room = "a".repeat(64);
        let valid_author = |author: &str| author == "author";
        let storage = HistoryStorage::<TestReply>::new(directory.clone(), valid_author);
        let path = storage.room_path(&room).unwrap();
        let message = |number: u64| -> ChatMessage<TestReply> {
            serde_json::from_value(serde_json::json!({
                "id": number.to_string(), "author": "author", "name": "Имя",
                "text": "Текст истории", "timestamp": number,
            }))
            .unwrap()
        };
        for number in 1..=80 {
            storage.append(&room, &message(number), number).unwrap();
        }
        let before = storage.build_timeline(&room).unwrap();
        let checkpoint_end = path.metadata().unwrap().len();
        assert!(path.with_extension("timeline-v1").is_file());
        storage.append(&room, &message(81), 81).unwrap();

        let reopened = HistoryStorage::<TestReply>::new(directory, valid_author);
        let mut reader = reopened.timeline_reader(&room).unwrap().unwrap();
        let appended = reopened.timeline_checkpoint(&room, &mut reader).unwrap();
        assert_eq!(appended.scan_start, checkpoint_end);
        assert_eq!(appended.index.rows(TextChannel::General).len(), 81);
        drop(reader);

        let shortened = path.with_extension("replacement");
        let history = fs::read(&path).unwrap();
        let first_line_end = history.iter().position(|byte| *byte == b'\n').unwrap() + 1;
        fs::write(&shortened, &history[first_line_end..]).unwrap();
        fs::rename(shortened, &path).unwrap();
        let rows = before.index.rows(TextChannel::General);
        assert_eq!(
            reopened.timeline_rows(&room, &rows[3..7]).unwrap()[0]
                .message
                .id,
            "4"
        );
        let mut reader = reopened.timeline_reader(&room).unwrap().unwrap();
        let refreshed = reopened.timeline_checkpoint(&room, &mut reader).unwrap();
        assert_eq!(refreshed.scan_start, 0);
        assert_eq!(
            reopened.timeline_rows(&room, &rows[60..66]).unwrap()[0]
                .message
                .id,
            "61"
        );
        assert!(Arc::ptr_eq(
            &refreshed,
            &reopened.timeline_checkpoint(&room, &mut reader).unwrap()
        ));
    }
}
