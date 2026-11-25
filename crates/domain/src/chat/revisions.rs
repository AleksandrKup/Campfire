//! Revision ordering and the rules for editing or deleting a chat message.

use super::{ChatMessage, MAX_CHAT_MESSAGE_BYTES, valid_id};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MessageVersion {
    pub counter: u64,
    pub nonce: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MessageRevision {
    pub schema_version: u8,
    pub version: MessageVersion,
    pub changed_at: u64,
    pub deleted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum MessageOperation {
    Edit { text: String },
    Delete,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MessageChange {
    pub message_id: String,
    pub version: MessageVersion,
    pub changed_at: u64,
    pub operation: MessageOperation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevisionError {
    InvalidVersion,
    InvalidNonce,
    WrongAuthor,
    Deleted,
    VersionExhausted,
    InvalidMessageId,
    TextTooLong,
    WrongTarget,
    EmptyEdit,
    UnsupportedFormat,
    InvalidDeletion,
    DifferentChannel,
}

impl fmt::Display for RevisionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidVersion => "Неверная версия правки сообщения",
            Self::InvalidNonce => "Неверный идентификатор правки сообщения",
            Self::WrongAuthor => "Можно изменять только свои сообщения",
            Self::Deleted => "Сообщение уже удалено",
            Self::VersionExhausted => "Достигнут предел версий сообщения",
            Self::InvalidMessageId => "Неверный идентификатор сообщения",
            Self::TextTooLong => "Сообщение слишком длинное",
            Self::WrongTarget => "Правка не принадлежит автору сообщения",
            Self::EmptyEdit => "Для пустого сообщения используй удаление",
            Self::UnsupportedFormat => "Формат правки сообщения требует обновления Campfire",
            Self::InvalidDeletion => "Удалённое сообщение содержит прежние данные",
            Self::DifferentChannel => "Правка не может перенести сообщение в другой канал",
        })
    }
}

impl std::error::Error for RevisionError {}

type Result<T> = std::result::Result<T, RevisionError>;

impl MessageVersion {
    fn validate(&self) -> Result<()> {
        if self.counter == 0 {
            return Err(RevisionError::InvalidVersion);
        }
        if self.nonce.len() != 32 || !self.nonce.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(RevisionError::InvalidNonce);
        }
        Ok(())
    }
}

impl MessageChange {
    pub fn from_snapshot<Reply>(message: &ChatMessage<Reply>) -> Result<Option<Self>> {
        message.validate_revision()?;
        Ok(message.revision.as_ref().map(|revision| Self {
            message_id: message.id.clone(),
            version: revision.version.clone(),
            changed_at: revision.changed_at,
            operation: if revision.deleted {
                MessageOperation::Delete
            } else {
                MessageOperation::Edit {
                    text: message.text.clone(),
                }
            },
        }))
    }

    /// The caller supplies the nonce and timestamp from its runtime.
    pub fn new<Reply>(
        message: &ChatMessage<Reply>,
        author: &str,
        operation: MessageOperation,
        nonce: String,
        changed_at: u64,
    ) -> Result<Self> {
        message.validate_revision()?;
        if message.author != author {
            return Err(RevisionError::WrongAuthor);
        }
        if message.is_deleted() {
            return Err(RevisionError::Deleted);
        }
        let counter = message
            .revision
            .as_ref()
            .map_or(0, |revision| revision.version.counter)
            .checked_add(1)
            .ok_or(RevisionError::VersionExhausted)?;
        let change = Self {
            message_id: message.id.clone(),
            version: MessageVersion { counter, nonce },
            changed_at,
            operation,
        };
        change.validate()?;
        Ok(change)
    }

    pub fn validate(&self) -> Result<()> {
        if !valid_id(&self.message_id) {
            return Err(RevisionError::InvalidMessageId);
        }
        self.version.validate()?;
        if let MessageOperation::Edit { text } = &self.operation
            && text.len() > MAX_CHAT_MESSAGE_BYTES
        {
            return Err(RevisionError::TextTooLong);
        }
        Ok(())
    }

    pub fn apply_to<Reply>(
        &self,
        authenticated_author: &str,
        message: &mut ChatMessage<Reply>,
    ) -> Result<bool> {
        self.validate()?;
        message.validate_revision()?;
        if message.author != authenticated_author || message.id != self.message_id {
            return Err(RevisionError::WrongTarget);
        }
        let deleting = matches!(self.operation, MessageOperation::Delete);
        if let Some(current) = &message.revision {
            if current.deleted {
                if !deleting || self.version <= current.version {
                    return Ok(false);
                }
            } else if !deleting && self.version <= current.version {
                return Ok(false);
            }
        }
        match &self.operation {
            MessageOperation::Edit { text } => {
                if text.trim().is_empty() && !message.has_files() && message.media.is_none() {
                    return Err(RevisionError::EmptyEdit);
                }
                message.text.clone_from(text);
            }
            MessageOperation::Delete => {
                message.text.clear();
                message.attachment = None;
                message.attachments.clear();
                message.image_previews.clear();
                message.media = None;
                message.reply_to = None;
            }
        }
        message.revision = Some(MessageRevision {
            schema_version: 1,
            version: self.version.clone(),
            changed_at: self.changed_at,
            deleted: deleting,
        });
        Ok(true)
    }
}

pub(super) fn read_revision<'de, Deserializer: serde::Deserializer<'de>>(
    deserializer: Deserializer,
) -> std::result::Result<Option<MessageRevision>, Deserializer::Error> {
    let revision = Option::<MessageRevision>::deserialize(deserializer)?;
    if let Some(revision) = &revision {
        if revision.schema_version != 1 {
            return Err(serde::de::Error::custom(RevisionError::UnsupportedFormat));
        }
        revision
            .version
            .validate()
            .map_err(serde::de::Error::custom)?;
    }
    Ok(revision)
}

impl<Reply> ChatMessage<Reply> {
    pub fn is_deleted(&self) -> bool {
        self.revision
            .as_ref()
            .is_some_and(|revision| revision.deleted)
    }

    pub fn validate_revision(&self) -> Result<()> {
        if let Some(revision) = &self.revision {
            if revision.schema_version != 1 {
                return Err(RevisionError::UnsupportedFormat);
            }
            revision.version.validate()?;
            if revision.deleted
                && (!self.text.is_empty()
                    || self.has_files()
                    || !self.image_previews.is_empty()
                    || self.media.is_some()
                    || self.reply_to.is_some())
            {
                return Err(RevisionError::InvalidDeletion);
            }
        }
        Ok(())
    }

    pub fn merge_revision(&mut self, incoming: &Self) -> Result<bool> {
        if self.channel != incoming.channel {
            return Err(RevisionError::DifferentChannel);
        }
        let Some(change) = MessageChange::from_snapshot(incoming)? else {
            return Ok(false);
        };
        change.apply_to(&incoming.author, self)
    }
}
