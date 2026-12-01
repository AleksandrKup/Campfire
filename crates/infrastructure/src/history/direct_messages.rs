use anyhow::{Context, Result};
use campfire_application::chat::direct_messages::{ContactId, History, HistoryError};
use campfire_domain::chat::direct_messages::Entry;
use std::{fs, io::ErrorKind, path::PathBuf, sync::Mutex};

pub struct JsonHistory {
    directory: PathBuf,
    writes: Mutex<()>,
}

impl JsonHistory {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            writes: Mutex::default(),
        }
    }

    fn path(&self, contact: &ContactId) -> PathBuf {
        const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut filename = String::with_capacity(69);
        for byte in contact {
            filename.push(char::from(HEX_DIGITS[(byte >> 4) as usize]));
            filename.push(char::from(HEX_DIGITS[(byte & 15) as usize]));
        }
        filename.push_str(".json");
        self.directory.join(filename)
    }

    fn load(&self, contact: &ContactId) -> Result<Vec<Entry>> {
        let bytes = match fs::read(self.path(contact)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error).context("read direct message history"),
        };
        serde_json::from_slice(&bytes).context("decode direct message history")
    }

    fn record(&self, contact: &ContactId, entry: Entry) -> Result<(Entry, bool)> {
        entry.message.validate()?;
        let _write = self
            .writes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut history = self.load(contact)?;
        let (stored, changed) = entry.record_in(&mut history)?;
        if changed {
            fs::create_dir_all(&self.directory)?;
            crate::storage::write_atomically(&self.path(contact), &serde_json::to_vec(&history)?)
                .context("write direct message history")?;
        }
        Ok((stored, changed))
    }
}

impl History for JsonHistory {
    fn load(&self, contact: &ContactId) -> Result<Vec<Entry>, HistoryError> {
        JsonHistory::load(self, contact).map_err(anyhow::Error::into_boxed_dyn_error)
    }

    fn record(&self, contact: &ContactId, entry: Entry) -> Result<(Entry, bool), HistoryError> {
        JsonHistory::record(self, contact, entry).map_err(anyhow::Error::into_boxed_dyn_error)
    }
}

#[cfg(feature = "test-support")]
pub(super) mod test_support;
