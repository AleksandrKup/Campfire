use anyhow::{Context, Result, ensure};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub(crate) const MAX_TEXT_BYTES: usize = 4096;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) struct Message {
    pub id: String,
    pub text: String,
    pub timestamp: u64,
}

impl Message {
    pub fn new(text: &str) -> Result<Self> {
        let message = Self {
            id: crate::networking::room::random_id(),
            text: text.trim().to_owned(),
            timestamp: crate::networking::room::timestamp(),
        };
        message.validate()?;
        Ok(message)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.id.len() == 22
                && self
                    .id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                && self.text.len() <= MAX_TEXT_BYTES
                && !self.text.trim().is_empty()
                && self
                    .text
                    .chars()
                    .all(|character| !character.is_control()
                        || matches!(character, '\n' | '\r' | '\t')),
            "Некорректное личное сообщение"
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Delivery {
    Pending,
    Delivered,
    Received,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) struct Entry {
    pub message: Message,
    pub delivery: Delivery,
}

impl Entry {
    pub fn same_message(&self, other: &Self) -> bool {
        self.message.id == other.message.id
            && (self.delivery == Delivery::Received) == (other.delivery == Delivery::Received)
    }
}

#[derive(Clone)]
pub(crate) struct History {
    directory: PathBuf,
    writes: Arc<Mutex<()>>,
}

impl History {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            writes: Arc::default(),
        }
    }

    pub fn load(&self, contact: EndpointId) -> Result<Vec<Entry>> {
        let bytes = match fs::read(self.path(contact)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error).context("Не удалось прочитать личную переписку"),
        };
        serde_json::from_slice(&bytes).context("Повреждена история личной переписки")
    }

    pub fn record(&self, contact: EndpointId, entry: Entry) -> Result<(Entry, bool)> {
        entry.message.validate()?;
        let _write = self
            .writes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut history = self.load(contact)?;
        if let Some(saved) = history.iter_mut().find(|saved| saved.same_message(&entry)) {
            ensure!(
                saved.message == entry.message,
                "ID личного сообщения уже занят"
            );
            if saved.delivery == entry.delivery || entry.delivery == Delivery::Pending {
                return Ok((saved.clone(), false));
            }
            saved.delivery = entry.delivery;
        } else {
            history.push(entry.clone());
        }
        fs::create_dir_all(&self.directory)?;
        crate::storage::write_atomically(&self.path(contact), &serde_json::to_vec(&history)?)
            .context("Не удалось сохранить личную переписку")?;
        Ok((entry, true))
    }

    fn path(&self, contact: EndpointId) -> PathBuf {
        self.directory.join(format!("{contact}.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipts_survive_reload_and_incoming_and_outgoing_ids_are_independent() -> Result<()> {
        let root = crate::storage::DataPaths::initialize()?
            .settings
            .join("Diagnostics")
            .join(crate::networking::room::random_id());
        let history = History::new(root.clone());
        let contact = iroh::SecretKey::generate().public();
        let message = Message::new("Проверка")?;
        let pending = Entry {
            message: message.clone(),
            delivery: Delivery::Pending,
        };
        assert!(history.record(contact, pending.clone())?.1);
        let delivered = Entry {
            message: message.clone(),
            delivery: Delivery::Delivered,
        };
        assert!(history.record(contact, delivered.clone())?.1);
        let received = Entry {
            message,
            delivery: Delivery::Received,
        };
        assert!(history.record(contact, received.clone())?.1);
        let reopened = History::new(root);
        assert_eq!(
            reopened.record(contact, pending)?,
            (delivered.clone(), false)
        );
        assert_eq!(
            reopened.record(contact, received.clone())?,
            (received.clone(), false)
        );
        assert_eq!(reopened.load(contact)?, [delivered, received.clone()]);
        let mut conflicting = received;
        conflicting.message.text = "Другое содержание".into();
        assert!(reopened.record(contact, conflicting).is_err());
        Ok(())
    }
}
