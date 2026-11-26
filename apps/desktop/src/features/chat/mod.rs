pub(crate) mod attachments;
#[cfg(test)]
pub(crate) mod channels;
#[cfg(test)]
pub(crate) mod direct_messages;
#[cfg(test)]
mod identity;

#[cfg(test)]
mod mentions;
#[cfg(test)]
mod pins;
#[cfg(test)]
mod reactions;
pub(crate) use campfire_networking::chat::replies;
#[cfg(test)]
pub(crate) mod revisions;

pub(crate) use campfire_domain::chat::MAX_CHAT_MESSAGE_BYTES;
pub(crate) use campfire_networking::chat::ChatMessage;
#[cfg(test)]
pub(crate) use identity::MessageKey;
