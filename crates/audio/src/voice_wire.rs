//! Voice codec headers and datagram routing envelopes.

use campfire_domain::voice_channels::{VoiceChannel, VoicePacketRoute};
use std::num::NonZeroU64;

const VOICE_MAGIC: &[u8; 4] = b"CFO1";
pub(super) const VOICE_HEADER_BYTES: usize = 20;
// At 128 kbit/s, 20 ms averages 320 bytes. Leave room for VBR peaks
// while keeping a frame and its routing header in one QUIC datagram.
pub(super) const MAX_VOICE_PAYLOAD_BYTES: usize = 512;

const ROUTED_VOICE_MAGIC: &[u8; 4] = b"CFVC";
const ROUTED_VOICE_VERSION: u8 = 1;
pub const ROUTED_VOICE_HEADER_BYTES: usize = 22;

#[derive(Clone, Copy)]
pub struct VoiceHeader {
    pub session: u64,
    pub sequence: u64,
}

impl VoiceHeader {
    /// Read the header of a complete encoded voice packet.
    pub fn parse(packet: &[u8]) -> Option<Self> {
        if !(VOICE_HEADER_BYTES + 1..=VOICE_HEADER_BYTES + MAX_VOICE_PAYLOAD_BYTES)
            .contains(&packet.len())
            || !packet.starts_with(VOICE_MAGIC)
        {
            return None;
        }
        Some(Self {
            session: u64::from_be_bytes(packet[4..12].try_into().ok()?),
            sequence: u64::from_be_bytes(packet[12..VOICE_HEADER_BYTES].try_into().ok()?),
        })
    }

    pub(super) fn encode(self) -> [u8; VOICE_HEADER_BYTES] {
        let mut header = [0; VOICE_HEADER_BYTES];
        header[..4].copy_from_slice(VOICE_MAGIC);
        header[4..12].copy_from_slice(&self.session.to_be_bytes());
        header[12..].copy_from_slice(&self.sequence.to_be_bytes());
        header
    }
}

pub fn encode_route(route: VoicePacketRoute) -> [u8; ROUTED_VOICE_HEADER_BYTES] {
    let mut header = [0; ROUTED_VOICE_HEADER_BYTES];
    header[..4].copy_from_slice(ROUTED_VOICE_MAGIC);
    header[4] = ROUTED_VOICE_VERSION;
    header[5] = match route.channel {
        VoiceChannel::General => 0,
        VoiceChannel::Games => 1,
        VoiceChannel::Chill => 2,
    };
    header[6..14].copy_from_slice(&route.source_epoch.get().to_be_bytes());
    header[14..].copy_from_slice(&route.destination_epoch.get().to_be_bytes());
    header
}

/// Read the datagram envelope. The receiver validates the encoded voice packet separately.
pub fn parse_route(packet: &[u8]) -> Option<VoicePacketRoute> {
    if packet.len() <= ROUTED_VOICE_HEADER_BYTES
        || !packet.starts_with(ROUTED_VOICE_MAGIC)
        || packet[4] != ROUTED_VOICE_VERSION
    {
        return None;
    }
    let channel = match packet[5] {
        0 => VoiceChannel::General,
        1 => VoiceChannel::Games,
        2 => VoiceChannel::Chill,
        _ => return None,
    };
    Some(VoicePacketRoute {
        channel,
        source_epoch: NonZeroU64::new(u64::from_be_bytes(packet[6..14].try_into().ok()?))?,
        destination_epoch: NonZeroU64::new(u64::from_be_bytes(
            packet[14..ROUTED_VOICE_HEADER_BYTES].try_into().ok()?,
        ))?,
    })
}
