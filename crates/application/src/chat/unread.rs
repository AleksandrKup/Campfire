use crate::{chat::room_actions::MessageTarget, room::TextChannel};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub count: u64,
    pub first: Option<MessageTarget>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Room {
    pub id: String,
    pub channels: [Channel; 3],
}

impl Room {
    pub fn channel(&self, channel: TextChannel) -> &Channel {
        &self.channels[match channel {
            TextChannel::General => 0,
            TextChannel::Games => 1,
            TextChannel::Media => 2,
        }]
    }

    pub fn total(&self) -> u64 {
        self.channels
            .iter()
            .fold(0, |total, channel| total.saturating_add(channel.count))
    }
}
