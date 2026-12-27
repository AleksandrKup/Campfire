use super::playback::{PlaybackChannel, VoicePlayback};
use crate::voice_codec::{self, VoiceHeader};
use bytes::Bytes;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

// A busy source may replace its own oldest 240 ms, never another speaker.
const MAX_PENDING_PACKETS_PER_PEER: usize = 12;
const SEQUENCE_WINDOW: u32 = u128::BITS;
const RETIRED_SESSIONS: usize = 8;

pub(super) struct ReceivedVoice {
    peer: String,
    header: VoiceHeader,
    payload: Bytes,
    volume_percent: u16,
    arrived_at: Instant,
    generation: u64,
    active: Arc<AtomicBool>,
}

#[derive(Default)]
struct PeerInbox {
    packets: VecDeque<ReceivedVoice>,
    session: Option<u64>,
    retired: VecDeque<u64>,
    latest_sequence: Option<u64>,
    seen: u128,
    active: Arc<AtomicBool>,
}

impl PeerInbox {
    fn new() -> Self {
        Self {
            active: Arc::new(AtomicBool::new(true)),
            ..Default::default()
        }
    }

    fn accepts(&mut self, header: VoiceHeader) -> bool {
        if self.session != Some(header.session) {
            if self.retired.contains(&header.session) {
                return false;
            }
            if let Some(previous) = self.session.replace(header.session) {
                if self.retired.len() == RETIRED_SESSIONS {
                    self.retired.pop_front();
                }
                self.retired.push_back(previous);
            }
            // A new microphone session supersedes any queued old capture.
            self.packets.clear();
            self.latest_sequence = None;
            self.seen = 0;
        }
        match self.latest_sequence {
            None => {
                self.latest_sequence = Some(header.sequence);
                self.seen = 1;
            }
            Some(latest) if header.sequence > latest => {
                let advance = header.sequence - latest;
                self.seen = if advance >= u64::from(SEQUENCE_WINDOW) {
                    1
                } else {
                    (self.seen << advance) | 1
                };
                self.latest_sequence = Some(header.sequence);
            }
            Some(latest) => {
                let behind = latest - header.sequence;
                if behind >= u64::from(SEQUENCE_WINDOW) || self.seen & (1_u128 << behind) != 0 {
                    return false;
                }
                self.seen |= 1_u128 << behind;
            }
        }
        true
    }
}

#[derive(Default)]
struct PendingVoices {
    peers: HashMap<String, PeerInbox>,
    allowed: Option<HashSet<String>>,
}

#[derive(Clone, Default)]
pub(super) struct VoiceInbox {
    pending: Arc<Mutex<PendingVoices>>,
    generation: Arc<AtomicU64>,
}

impl VoiceInbox {
    pub(super) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn receive(&self, peer: String, packet: &Bytes, volume_percent: u16) {
        self.receive_in_generation(peer, packet, volume_percent, self.generation());
    }

    pub(super) fn receive_in_generation(
        &self,
        peer: String,
        packet: &Bytes,
        volume_percent: u16,
        generation: u64,
    ) {
        let Some((header, payload)) = voice_codec::parse_packet(packet) else {
            return;
        };
        let arrived_at = Instant::now();
        #[cfg(feature = "test-support")]
        crate::trace_voice(header, "receive");
        if let Ok(mut pending) = self.pending.lock() {
            // A producer can be delayed by a volume change or an inbox flush.
            // Reject it before it can retire the current microphone session.
            if generation != self.generation() {
                return;
            }
            if pending
                .allowed
                .as_ref()
                .is_some_and(|allowed| !allowed.contains(&peer))
            {
                return;
            }
            let inbox = pending
                .peers
                .entry(peer.clone())
                .or_insert_with(PeerInbox::new);
            if !inbox.accepts(header) {
                return;
            }
            let evicted = if inbox.packets.len() == MAX_PENDING_PACKETS_PER_PEER {
                inbox.packets.pop_front()
            } else {
                None
            };
            inbox.packets.push_back(ReceivedVoice {
                peer,
                header,
                payload,
                volume_percent,
                arrived_at,
                generation,
                active: inbox.active.clone(),
            });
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

    fn take_pending(&self, batch: &mut VecDeque<ReceivedVoice>) {
        // Never wait for a producer on the device callback. Each round takes
        // at most one frame from each source; a burst cannot monopolize it.
        let Ok(mut pending) = self.pending.try_lock() else {
            return;
        };
        for _ in 0..MAX_PENDING_PACKETS_PER_PEER {
            let mut found = false;
            for inbox in pending.peers.values_mut() {
                if let Some(packet) = inbox.packets.pop_front() {
                    batch.push_back(packet);
                    found = true;
                }
            }
            if !found {
                break;
            }
        }
    }

    pub(super) fn drain(
        &self,
        channels: &mut HashMap<String, PlaybackChannel>,
        batch: &mut VecDeque<ReceivedVoice>,
        deafened: bool,
    ) {
        self.take_pending(batch);
        for received in batch.drain(..) {
            if !deafened {
                self.insert(channels, received);
            }
        }
    }

    fn insert(&self, channels: &mut HashMap<String, PlaybackChannel>, received: ReceivedVoice) {
        if received.generation != self.generation.load(Ordering::Acquire)
            || !received.active.load(Ordering::Acquire)
        {
            return;
        }
        let voice = channels.entry(received.peer).or_default();
        if voice
            .voice_source
            .as_ref()
            .is_none_or(|source| !Arc::ptr_eq(source, &received.active))
        {
            // A participant can leave and return between device callbacks. The
            // new inbox owns a distinct decoder even with the same peer ID.
            *voice = PlaybackChannel {
                voice_source: Some(received.active),
                ..Default::default()
            };
        }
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

    // Muting playback or recovering an output does not change the voice route.
    // Preserve retired sessions and the duplicate window just like the mixer.
    pub(super) fn discard_pending(&self) {
        if let Ok(mut pending) = self.pending.lock() {
            self.generation.fetch_add(1, Ordering::AcqRel);
            for inbox in pending.peers.values_mut() {
                inbox.packets.clear();
            }
        }
    }

    pub(super) fn reset(&self) {
        if let Ok(mut pending) = self.pending.lock() {
            self.generation.fetch_add(1, Ordering::AcqRel);
            for inbox in pending.peers.values() {
                inbox.active.store(false, Ordering::Release);
            }
            pending.peers.clear();
        }
    }

    pub(super) fn update_pending_volume(&self, peer: &str, volume_percent: u16) {
        let volume_percent = volume_percent.min(200);
        // New packets use the updated setting under Audio's per-peer volume lock.
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(inbox) = pending.peers.get_mut(peer) else {
            return;
        };
        inbox.packets.retain_mut(|received| {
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

    pub(super) fn retain_peers(&self, allowed: &HashSet<String>) {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        pending.peers.retain(|peer, inbox| {
            let keep = allowed.contains(peer);
            if !keep {
                inbox.active.store(false, Ordering::Release);
            }
            keep
        });
        pending.allowed = Some(allowed.clone());
    }

    pub(super) fn remove_peer(&self, peer: &str) {
        if let Ok(mut pending) = self.pending.lock() {
            if let Some(inbox) = pending.peers.remove(peer) {
                inbox.active.store(false, Ordering::Release);
            }
            if let Some(allowed) = &mut pending.allowed {
                allowed.remove(peer);
            }
        }
    }
}

#[cfg(feature = "test-support")]
pub mod test_support;
