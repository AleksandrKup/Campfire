//! Voice channels available in every room.

use serde::{Deserialize, Serialize};
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceChannel {
    #[default]
    General,
    Games,
    Chill,
}

impl VoiceChannel {
    pub const ALL: [Self; 3] = [Self::General, Self::Games, Self::Chill];
}

/// The channel and generation currently bound to one endpoint's voice session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VoiceRoute {
    #[default]
    Detached,
    Joined {
        channel: VoiceChannel,
        epoch: NonZeroU64,
    },
}

impl VoiceRoute {
    pub fn from_presence(joined: bool, channel: Option<VoiceChannel>, epoch: u64) -> Self {
        match (joined, channel, NonZeroU64::new(epoch)) {
            (true, Some(channel), Some(epoch)) => Self::Joined { channel, epoch },
            _ => Self::Detached,
        }
    }

    pub fn channel(self) -> Option<VoiceChannel> {
        match self {
            Self::Detached => None,
            Self::Joined { channel, .. } => Some(channel),
        }
    }

    pub fn epoch(self) -> Option<NonZeroU64> {
        match self {
            Self::Detached => None,
            Self::Joined { epoch, .. } => Some(epoch),
        }
    }
}

/// A voice packet can reach only the matching generations in its channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoicePacketRoute {
    pub channel: VoiceChannel,
    pub source_epoch: NonZeroU64,
    pub destination_epoch: NonZeroU64,
}

impl VoicePacketRoute {
    pub fn between(source: VoiceRoute, destination: VoiceRoute) -> Option<Self> {
        let (
            VoiceRoute::Joined {
                channel,
                epoch: source_epoch,
            },
            VoiceRoute::Joined {
                channel: destination_channel,
                epoch: destination_epoch,
            },
        ) = (source, destination)
        else {
            return None;
        };
        (channel == destination_channel).then_some(Self {
            channel,
            source_epoch,
            destination_epoch,
        })
    }

    pub fn matches(self, source: VoiceRoute, destination: VoiceRoute) -> bool {
        Some(self) == Self::between(source, destination)
    }
}
