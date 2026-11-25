use super::valid_id;
use serde::{Deserialize, Serialize};
use std::{error::Error, fmt};

pub const MAX_TEXT_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageError {
    InvalidMessage,
    ConflictingId,
}

impl fmt::Display for MessageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidMessage => "Некорректное личное сообщение",
            Self::ConflictingId => "ID личного сообщения уже занят",
        })
    }
}

impl Error for MessageError {}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Message {
    pub id: String,
    pub text: String,
    pub timestamp: u64,
}

impl Message {
    pub fn new(text: &str, id: String, timestamp: u64) -> Result<Self, MessageError> {
        let message = Self {
            id,
            text: text.trim().to_owned(),
            timestamp,
        };
        message.validate()?;
        Ok(message)
    }

    pub fn validate(&self) -> Result<(), MessageError> {
        if self.id.len() != 22
            || !valid_id(&self.id)
            || self.text.len() > MAX_TEXT_BYTES
            || self.text.trim().is_empty()
            || self
                .text
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
        {
            return Err(MessageError::InvalidMessage);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Pending,
    Delivered,
    Received,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub message: Message,
    pub delivery: Delivery,
}

impl Entry {
    pub fn same_message(&self, other: &Self) -> bool {
        self.message.id == other.message.id
            && (self.delivery == Delivery::Received) == (other.delivery == Delivery::Received)
    }

    pub fn record_in(self, entries: &mut Vec<Self>) -> Result<(Self, bool), MessageError> {
        if let Some(saved) = entries.iter_mut().find(|saved| saved.same_message(&self)) {
            if saved.message != self.message {
                return Err(MessageError::ConflictingId);
            }
            if saved.delivery == self.delivery || self.delivery == Delivery::Pending {
                return Ok((saved.clone(), false));
            }
            saved.delivery = self.delivery;
        } else {
            entries.push(self.clone());
        }
        Ok((self, true))
    }
}
