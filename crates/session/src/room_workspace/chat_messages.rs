use super::Controller;
use crate::{
    chat::ChatMessage, chat::MAX_CHAT_MESSAGE_BYTES, chat::MessageKey,
    chat::replies::ReplyReference,
};
use campfire_application::{
    chat::media::ChatMedia, chat::room_actions::MessageTarget,
    chat::room_reactions::ReactionSummary, history::HistoryWriteState, room::RoomError,
    room::RoomMessage, room::TextChannel, session::QueueUnavailable,
};
use campfire_networking::room::Command;
use std::sync::Arc;

impl Controller {
    pub(super) fn send(
        &mut self,
        channel: TextChannel,
        mut text: String,
        media: Option<Arc<ChatMedia>>,
        reply_to: Option<MessageTarget>,
    ) -> Result<(), RoomError> {
        let Some(session) = self.room.as_mut().filter(|session| session.room.is_some()) else {
            return Err(RoomError::NotConnected);
        };
        if session.pending_send.is_some() || self.history.write_state() == HistoryWriteState::Full {
            return Err(RoomError::Queue(QueueUnavailable::Full));
        }
        text.truncate(text.trim_end().len());
        if text.is_empty() && media.is_none() {
            return Err(RoomError::EmptyMessage);
        }
        if media
            .as_ref()
            .is_some_and(|media| !media.has_valid_metadata())
        {
            return Err(RoomError::InvalidMedia);
        }
        if text.len() > MAX_CHAT_MESSAGE_BYTES {
            return Err(RoomError::MessageTooLong);
        }
        let reply_to = reply_to
            .map(|target| {
                let key = MessageKey::from_parts(&target.author_id, &target.message_id);
                let reference = ReplyReference::new(&target.author_id, &target.message_id);
                if session.index.row(&key).is_some_and(|row| !row.deleted) && reference.is_valid() {
                    Ok(reference)
                } else {
                    Err(RoomError::ReplyUnavailable)
                }
            })
            .transpose()?;
        let id = campfire_infrastructure::random_id();
        session
            .connection
            .commands()
            .try_send(Command::Text {
                id: id.clone(),
                channel,
                text,
                media: media.map(Arc::unwrap_or_clone),
                reply_to,
            })
            .map_err(RoomError::Queue)?;
        session.pending_send = Some(id);
        Ok(())
    }
}

pub(super) fn message_view(
    message: ChatMessage,
    own_id: &str,
    reactions: ReactionSummary,
) -> RoomMessage {
    let deleted = message.is_deleted();
    let own = message.author == own_id;
    let editable = own && !deleted && !message.text.is_empty();
    let attachments = if deleted {
        Vec::new()
    } else {
        message.files().cloned().collect()
    };
    RoomMessage {
        edited: message.revision.is_some() && !deleted,
        own,
        deleted,
        editable,
        attachments,
        reply_to: message.reply_to.map(|reference| {
            let (author, id) = reference.key();
            MessageTarget {
                author_id: author.into(),
                message_id: id.into(),
            }
        }),
        author_id: message.author,
        reactions,
        id: message.id,
        author: message.name,
        text: if deleted { String::new() } else { message.text },
        media: message.media.as_ref().map(Into::into),
        media_payload: message.media.map(Arc::new),
        timestamp: message.timestamp,
        channel: message.channel,
    }
}
