use bytes::Bytes;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) const SAMPLE_RATE: u32 = 48_000;
pub(super) const FRAME_SAMPLES: usize = 240;
const HEADER_BYTES: usize = 20;
const PACKET_BYTES: usize = HEADER_BYTES + FRAME_SAMPLES * 4;
// Frames are 5 ms. Start with 40 ms and keep at most 120 ms of queued audio.
const PREROLL_PACKETS: usize = 8;
const RECOVERY_PACKETS: usize = 4;
const MAX_PACKETS: usize = 24;
const MAX_CONCEALED_PACKETS: u8 = 3;

pub(super) struct ScreenAudioPacket {
    pub(super) session: u64,
    pub(super) sequence: u64,
    payload: Bytes,
}

pub(crate) struct ScreenAudioInput {
    pending: Mutex<VecDeque<ScreenAudioPacket>>,
    deafened: Arc<AtomicBool>,
    discard_pending: AtomicBool,
}

impl ScreenAudioInput {
    pub(super) fn new(deafened: Arc<AtomicBool>) -> Self {
        Self {
            pending: Mutex::default(),
            deafened,
            discard_pending: AtomicBool::new(false),
        }
    }

    pub(crate) fn is_packet(bytes: &[u8]) -> bool {
        bytes.len() == PACKET_BYTES && bytes.starts_with(b"CFA2")
    }

    pub(crate) fn submit(&self, bytes: Bytes) {
        if !Self::is_packet(&bytes) || self.deafened.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut pending) = self.pending.lock() {
            if self.discard_pending.swap(false, Ordering::AcqRel) {
                pending.clear();
            }
            if pending.len() == MAX_PACKETS {
                pending.pop_front();
            }
            pending.push_back(ScreenAudioPacket {
                session: u64::from_be_bytes(bytes[4..12].try_into().unwrap()),
                sequence: u64::from_be_bytes(bytes[12..HEADER_BYTES].try_into().unwrap()),
                payload: bytes.slice(HEADER_BYTES..),
            });
        }
    }

    pub(super) fn take(&self, batch: &mut VecDeque<ScreenAudioPacket>) {
        if let Ok(mut pending) = self.pending.try_lock() {
            if self.discard_pending.swap(false, Ordering::AcqRel) {
                pending.clear();
            }
            std::mem::swap(&mut *pending, batch);
        }
    }

    pub(super) fn clear(&self) {
        self.discard_pending.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct ScreenAudioBuffer {
    packets: BTreeMap<u64, Bytes>,
    next: Option<u64>,
    played_through: Option<u64>,
    last: Option<Bytes>,
    concealed: u8,
    recovering: bool,
    needs_preroll_check: bool,
    last_sample: [f32; 2],
}

impl ScreenAudioBuffer {
    pub(super) fn insert(&mut self, packet: ScreenAudioPacket) {
        let sequence = packet.sequence;
        if self.played_through.is_some_and(|played| sequence <= played) {
            return;
        }
        self.packets.entry(sequence).or_insert(packet.payload);
        self.needs_preroll_check = true;
        let latest = *self.packets.last_key_value().unwrap().0;
        let oldest = latest.saturating_sub(MAX_PACKETS as u64 - 1);
        while self
            .packets
            .first_key_value()
            .is_some_and(|(&first, _)| first < oldest)
        {
            self.packets.pop_first();
        }
        if self.next.is_some_and(|next| next < oldest) {
            // A stalled device should resume near live audio.
            self.next = None;
            self.last = None;
            self.concealed = 0;
            self.recovering = true;
        }
    }

    pub(super) fn fill(&mut self, samples: &mut VecDeque<[f32; 2]>) {
        if let Some(next) = self.next
            && !self.packets.contains_key(&next)
            && (self.last.is_none() || self.concealed == MAX_CONCEALED_PACKETS)
        {
            self.next = None;
            self.last = None;
            self.recovering = true;
            self.needs_preroll_check = true;
        }
        let sequence = match self.next {
            Some(sequence) => sequence,
            None => {
                if !std::mem::take(&mut self.needs_preroll_check) {
                    return;
                }
                let needed = if self.recovering {
                    RECOVERY_PACKETS
                } else {
                    PREROLL_PACKETS
                };
                let Some(first) = self.contiguous_start(needed) else {
                    self.last_sample = [0.0; 2];
                    return;
                };
                while self
                    .packets
                    .first_key_value()
                    .is_some_and(|(&sequence, _)| sequence < first)
                {
                    self.packets.pop_first();
                }
                first
            }
        };
        let recovered = self.recovering || self.concealed != 0;
        let payload = if let Some(payload) = self.packets.remove(&sequence) {
            self.recovering = false;
            self.concealed = 0;
            self.last = Some(payload.clone());
            payload
        } else if let Some(last) = &self.last {
            self.concealed += 1;
            last.clone()
        } else {
            return;
        };
        self.next = sequence.checked_add(1);
        self.played_through = Some(sequence);
        let preceding = self.last_sample;
        for (index, bytes) in payload.as_chunks::<4>().0.iter().enumerate() {
            let position = index as f32 / FRAME_SAMPLES as f32;
            let gain = if self.concealed == 0 {
                1.0
            } else {
                1.0 - (f32::from(self.concealed - 1) + position) / f32::from(MAX_CONCEALED_PACKETS)
            };
            let mut frame = [
                f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32768.0 * gain,
                f32::from(i16::from_le_bytes([bytes[2], bytes[3]])) / 32768.0 * gain,
            ];
            if (recovered || self.concealed != 0) && index < 24 {
                let blend = (index + 1) as f32 / 24.0;
                for channel in 0..2 {
                    frame[channel] = preceding[channel] * (1.0 - blend) + frame[channel] * blend;
                }
            }
            samples.push_back(frame);
            self.last_sample = frame;
        }
    }

    fn contiguous_start(&self, needed: usize) -> Option<u64> {
        if self.packets.len() < needed {
            return None;
        }
        let mut previous = None::<u64>;
        let mut count = 0;
        for &sequence in self.packets.keys() {
            if previous.and_then(|sequence| sequence.checked_add(1)) != Some(sequence) {
                count = 0;
            }
            count += 1;
            if count == needed {
                return Some(sequence - (needed as u64 - 1));
            }
            previous = Some(sequence);
        }
        None
    }

    #[cfg(test)]
    pub(super) fn played_through(&self) -> Option<u64> {
        self.played_through
    }
}
