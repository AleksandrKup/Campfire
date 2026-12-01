use super::playback::{PlaybackChannel, VoicePlayback};
use crate::voice_codec::{self, VoiceHeader};
use bytes::Bytes;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

const MAX_PENDING_PACKETS: usize = 256;

pub(super) struct ReceivedVoice {
    peer: String,
    header: VoiceHeader,
    payload: Bytes,
    volume_percent: u16,
    arrived_at: Instant,
    generation: u64,
}

#[derive(Clone, Default)]
pub(super) struct VoiceInbox {
    pending: Arc<Mutex<VecDeque<ReceivedVoice>>>,
    generation: Arc<AtomicU64>,
}

impl VoiceInbox {
    pub(super) fn receive(&self, peer: String, packet: &Bytes, volume_percent: u16) {
        let Some((header, payload)) = voice_codec::parse_packet(packet) else {
            return;
        };
        let arrived_at = Instant::now();
        #[cfg(feature = "test-support")]
        crate::trace_voice(header, "receive");
        let received = ReceivedVoice {
            peer,
            header,
            payload,
            volume_percent,
            arrived_at,
            generation: self.generation.load(Ordering::Acquire),
        };
        // Every packet follows the same FIFO. A mixer fast path could overtake
        // pending packets and reverse the order of Opus session changes.
        if let Ok(mut pending) = self.pending.lock() {
            let evicted = if pending.len() == MAX_PENDING_PACKETS {
                pending.pop_front()
            } else {
                None
            };
            pending.push_back(received);
            drop(pending);
            #[cfg(feature = "test-support")]
            {
                if let Some(evicted) = &evicted {
                    crate::trace_voice(evicted.header, "inbox_evicted");
                }
                crate::trace_voice(header, "inbox_queued");
            }
            drop(evicted);
        }
    }

    pub(super) fn drain(
        &self,
        channels: &mut HashMap<String, PlaybackChannel>,
        batch: &mut VecDeque<ReceivedVoice>,
        deafened: bool,
    ) {
        // The output callback never waits for a producer. Swapping two bounded
        // buffers releases the inbox before decoding or touching voice queues.
        let Ok(mut pending) = self.pending.try_lock() else {
            return;
        };
        std::mem::swap(&mut *pending, batch);
        drop(pending);
        for received in batch.drain(..) {
            if !deafened {
                self.insert(channels, received);
            }
        }
    }

    fn insert(&self, channels: &mut HashMap<String, PlaybackChannel>, received: ReceivedVoice) {
        if received.generation != self.generation.load(Ordering::Acquire) {
            return;
        }
        let voice = channels.entry(received.peer).or_default();
        voice.set_gain(f32::from(received.volume_percent.min(200)) / 100.0);
        if voice.gain == 0.0 || !voice.accepts_session(received.header.session) {
            return;
        }
        if voice.voice_playback.is_none() {
            let Ok(decoder) = voice_codec::VoiceDecoder::new() else {
                return;
            };
            voice.voice_playback = Some(VoicePlayback {
                buffer: Default::default(),
                decoder,
                history: Default::default(),
            });
        }
        if let Some(playback) = &mut voice.voice_playback {
            playback.buffer.insert(
                received.header.sequence,
                received.payload,
                received.arrived_at,
            );
            #[cfg(feature = "test-support")]
            crate::trace_voice(received.header, "buffered");
        }
    }

    pub(super) fn reset(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
    }

    pub(super) fn update_pending_volume(&self, peer: &str, volume_percent: u16) {
        let volume_percent = volume_percent.min(200);
        // New packets use the updated setting under Audio's per-peer volume lock.
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        pending.retain_mut(|received| {
            if received.peer != peer {
                return true;
            }
            if volume_percent == 0 || received.volume_percent == 0 {
                return false;
            }
            received.volume_percent = volume_percent;
            true
        });
    }

    #[cfg(feature = "test-support")]
    fn set_peer_volume(
        &self,
        channels: &mut HashMap<String, PlaybackChannel>,
        peer: &str,
        volume_percent: u16,
    ) {
        self.update_pending_volume(peer, volume_percent);
        channels
            .entry(peer.to_owned())
            .or_default()
            .set_gain(f32::from(volume_percent.min(200)) / 100.0);
    }

    pub(super) fn remove_peer(&self, peer: &str) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.retain(|packet| packet.peer != peer);
        }
    }
}

#[cfg(feature = "test-support")]
pub mod test_support;
