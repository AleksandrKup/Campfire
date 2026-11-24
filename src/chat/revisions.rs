use crate::networking::room::{ChatMessage, MAX_CHAT_MESSAGE_BYTES};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct MessageVersion {
    pub(crate) counter: u64,
    pub(crate) nonce: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct MessageRevision {
    pub(crate) schema_version: u8,
    pub(crate) version: MessageVersion,
    pub(crate) changed_at: u64,
    pub(crate) deleted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum MessageOperation {
    Edit { text: String },
    Delete,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct MessageChange {
    pub(crate) message_id: String,
    pub(crate) version: MessageVersion,
    pub(crate) changed_at: u64,
    pub(crate) operation: MessageOperation,
}

impl MessageVersion {
    fn validate(&self) -> Result<()> {
        ensure!(self.counter > 0, "Неверная версия правки сообщения");
        ensure!(
            self.nonce.len() == 32 && self.nonce.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "Неверный идентификатор правки сообщения"
        );
        Ok(())
    }
}

impl MessageChange {
    pub(crate) fn from_snapshot(message: &ChatMessage) -> Result<Option<Self>> {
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
    pub(crate) fn new(
        message: &ChatMessage,
        author: &str,
        operation: MessageOperation,
    ) -> Result<Self> {
        message.validate_revision()?;
        ensure!(
            message.author == author,
            "Можно изменять только свои сообщения"
        );
        ensure!(!message.is_deleted(), "Сообщение уже удалено");
        let counter = message
            .revision
            .as_ref()
            .map_or(0, |revision| revision.version.counter)
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Достигнут предел версий сообщения"))?;
        let change = Self {
            message_id: message.id.clone(),
            version: MessageVersion {
                counter,
                nonce: format!("{:032x}", rand::random::<u128>()),
            },
            changed_at: crate::networking::room::timestamp(),
            operation,
        };
        change.validate()?;
        Ok(change)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            crate::networking::files::valid_id(&self.message_id),
            "Неверный идентификатор сообщения"
        );
        self.version.validate()?;
        if let MessageOperation::Edit { text } = &self.operation {
            ensure!(
                text.len() <= MAX_CHAT_MESSAGE_BYTES,
                "Сообщение слишком длинное"
            );
        }
        Ok(())
    }

    pub(crate) fn apply_to(
        &self,
        authenticated_author: &str,
        message: &mut ChatMessage,
    ) -> Result<bool> {
        self.validate()?;
        message.validate_revision()?;
        ensure!(
            message.author == authenticated_author && message.id == self.message_id,
            "Правка не принадлежит автору сообщения"
        );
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
                ensure!(
                    !text.trim().is_empty() || message.has_files() || message.media.is_some(),
                    "Для пустого сообщения используй удаление"
                );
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

pub(crate) fn read_revision<'de, Deserializer: serde::Deserializer<'de>>(
    deserializer: Deserializer,
) -> std::result::Result<Option<MessageRevision>, Deserializer::Error> {
    let revision = Option::<MessageRevision>::deserialize(deserializer)?;
    if let Some(revision) = &revision {
        if revision.schema_version != 1 {
            return Err(serde::de::Error::custom(
                "Формат правки сообщения требует обновления Campfire",
            ));
        }
        revision
            .version
            .validate()
            .map_err(serde::de::Error::custom)?;
    }
    Ok(revision)
}

impl ChatMessage {
    pub(crate) fn is_deleted(&self) -> bool {
        self.revision
            .as_ref()
            .is_some_and(|revision| revision.deleted)
    }

    pub(crate) fn validate_revision(&self) -> Result<()> {
        if let Some(revision) = &self.revision {
            ensure!(
                revision.schema_version == 1,
                "Формат правки сообщения требует обновления Campfire"
            );
            revision.version.validate()?;
            ensure!(
                !revision.deleted
                    || (self.text.is_empty()
                        && !self.has_files()
                        && self.image_previews.is_empty()
                        && self.media.is_none()
                        && self.reply_to.is_none()),
                "Удалённое сообщение содержит прежние данные"
            );
        }
        Ok(())
    }

    pub(crate) fn merge_revision(&mut self, incoming: &Self) -> Result<bool> {
        ensure!(
            self.channel == incoming.channel,
            "Правка не может перенести сообщение в другой канал"
        );
        let Some(change) = MessageChange::from_snapshot(incoming)? else {
            return Ok(false);
        };
        change.apply_to(&incoming.author, self)
    }
}

#[cfg(test)]
mod tests;
