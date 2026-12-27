use bytes::Bytes;
use campfire_application::media_statistics::ScreenAudioStatistics;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub(super) const SAMPLE_RATE: u32 = 48_000;
pub(super) const FRAME_SAMPLES: usize = 240;
const HEADER_BYTES: usize = 20;
const PACKET_BYTES: usize = HEADER_BYTES + FRAME_SAMPLES * 4;
// Frames are 5 ms. Start with 40 ms and keep at most 120 ms of queued audio.
const PREROLL_PACKETS: usize = 8;
// Prefer an intact 40 ms preroll, but do not wait indefinitely for an ideal
// network. The output clock allows a sparse, concealable start after 80 ms.
const STARTUP_WAIT_SAMPLES: u32 = SAMPLE_RATE * 80 / 1_000;
const RECOVERY_PACKETS: usize = 4;
const RECOVERY_SPAN_PACKETS: u64 = RECOVERY_PACKETS as u64 + 2;
const MAX_PACKETS: usize = 24;
const MAX_CONCEALED_PACKETS: u8 = 3;

pub(super) struct ScreenAudioPacket {
    pub(super) session: u64,
    pub(super) sequence: u64,
    payload: Bytes,
}

#[cfg(feature = "test-support")]
pub(super) fn initial_packet_loss_cannot_starve_screen_audio() {
    let packet = |sequence| ScreenAudioPacket {
        session: 1,
        sequence,
        payload: Bytes::from([16_384i16.to_le_bytes(); FRAME_SAMPLES * 2].concat()),
    };
    // Both a new capture session and unmuting create a fresh buffer.
    for missing in [0, 3, 7] {
        let mut buffer = ScreenAudioBuffer::default();
        let mut samples = VecDeque::new();
        let mut first_played = None;
        for sequence in 0..240 {
            if sequence % 8 != missing {
                buffer.insert(packet(sequence));
            }
            for _ in 0..FRAME_SAMPLES {
                if samples.is_empty() {
                    buffer.fill(&mut samples);
                }
                if let Some(sample) = samples.pop_front() {
                    assert!(sample[0] > 0.0);
                    first_played.get_or_insert(sequence);
                } else if first_played.is_some_and(|first| sequence > first + 1) {
                    panic!("audible gap after startup at packet {sequence}");
                }
            }
        }
        assert!(first_played.is_some_and(|sequence| sequence <= 17));
        assert!(buffer.statistics().is_some());
    }

    let mut buffer = ScreenAudioBuffer::default();
    let mut samples = VecDeque::new();
    for sequence in 0..7 {
        buffer.insert(packet(sequence));
    }
    for _ in 0..FRAME_SAMPLES {
        buffer.fill(&mut samples);
        assert!(samples.is_empty(), "the normal 40 ms preroll must remain");
    }
    buffer.insert(packet(7));
    buffer.fill(&mut samples);
    assert_eq!(samples.len(), FRAME_SAMPLES);
    assert_eq!(buffer.played_through(), Some(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn underrun_measures_actual_silent_output_and_ignores_initial_preroll() {
        let mut buffer = ScreenAudioBuffer::default();
        let mut samples = VecDeque::new();
        let make_packet = |sequence| ScreenAudioPacket {
            session: 1,
            sequence,
            payload: Bytes::from(vec![0; FRAME_SAMPLES * 4]),
        };
        buffer.fill(&mut samples);
        assert_eq!(buffer.statistics(), None);
        for sequence in 0..8 {
            buffer.insert(make_packet(sequence));
        }
        for _ in 0..11 {
            buffer.fill(&mut samples);
            assert_eq!(samples.len(), FRAME_SAMPLES);
            samples.clear();
        }
        for _ in 0..480 {
            buffer.fill(&mut samples);
        }
        let gap = buffer.statistics().unwrap();
        assert_eq!(
            (gap.underruns, gap.current_gap_ms, gap.concealed_packets),
            (1, 10, 3)
        );
        for sequence in [14, 16, 17, 19] {
            buffer.insert(make_packet(sequence));
        }
        buffer.fill(&mut samples);
        let recovered = buffer.statistics().unwrap();
        assert_eq!(recovered.current_gap_ms, 0);
        assert_eq!(recovered.last_recovery_ms, Some(10));
        assert_eq!(recovered.longest_recovery_ms, Some(10));
        assert_eq!(samples.len(), FRAME_SAMPLES);
        buffer.insert(make_packet(14));
        assert_eq!(buffer.statistics().unwrap().late_or_repeated_packets, 1);
    }
}

/// Bounded input for CFA2 screen audio packets associated with a watched stream.
pub struct ScreenAudioInput {
    pending: Mutex<VecDeque<ScreenAudioPacket>>,
    deafened: Arc<AtomicBool>,
    discard_pending: AtomicBool,
    statistics: Mutex<Option<ScreenAudioStatistics>>,
    input_drops: AtomicU64,
}

impl ScreenAudioInput {
    pub(super) fn new(deafened: Arc<AtomicBool>) -> Self {
        Self {
            pending: Mutex::default(),
            deafened,
            discard_pending: AtomicBool::new(false),
            statistics: Mutex::default(),
            input_drops: AtomicU64::new(0),
        }
    }

    pub fn is_packet(bytes: &[u8]) -> bool {
        bytes.len() == PACKET_BYTES && bytes.starts_with(b"CFA2")
    }

    pub fn submit(&self, bytes: Bytes) {
        if !Self::is_packet(&bytes) || self.deafened.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut pending) = self.pending.lock() {
            if self.deafened.load(Ordering::Acquire) {
                return;
            }
            if self.discard_pending.swap(false, Ordering::AcqRel) {
                pending.clear();
            }
            if pending.len() == MAX_PACKETS {
                pending.pop_front();
                self.input_drops.fetch_add(1, Ordering::Relaxed);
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

    pub(super) fn publish_statistics(&self, buffer: &ScreenAudioBuffer) {
        if let Ok(mut snapshot) = self.statistics.try_lock() {
            *snapshot = buffer.statistics().map(|statistics| ScreenAudioStatistics {
                input_drops: self.input_drops.load(Ordering::Relaxed),
                ..statistics
            });
        }
    }

    pub(super) fn statistics(&self) -> Option<ScreenAudioStatistics> {
        *self.statistics.try_lock().ok()?
    }
}

#[derive(Default)]
pub(super) struct ScreenAudioBuffer {
    packets: BTreeMap<u64, Bytes>,
    candidate: Option<ScreenAudioPacket>,
    next: Option<u64>,
    played_through: Option<u64>,
    last: Option<Bytes>,
    concealed: u8,
    recovering: bool,
    needs_preroll_check: bool,
    last_sample: [f32; 2],
    silent_samples: u64,
    startup_wait_samples: u32,
    statistics: ScreenAudioStatistics,
}

impl ScreenAudioBuffer {
    // CFA2 session IDs are random and datagrams can be reordered. After a
    // rewatch the decoder has no history of the old session, so do not retire
    // a live stream on the evidence of a single late packet (or its duplicate).
    pub(super) fn confirm_switch(
        &mut self,
        packet: ScreenAudioPacket,
    ) -> Option<(ScreenAudioPacket, ScreenAudioPacket)> {
        if let Some(first) = self.candidate.take()
            && first.session == packet.session
            && first.sequence != packet.sequence
        {
            return Some((first, packet));
        }
        self.candidate = Some(packet);
        None
    }

    #[cfg(feature = "test-support")]
    pub(super) fn played_through(&self) -> Option<u64> {
        self.played_through
    }

    pub(super) fn insert(&mut self, packet: ScreenAudioPacket) {
        let sequence = packet.sequence;
        if self.played_through.is_some_and(|played| sequence <= played) {
            self.statistics.late_or_repeated_packets =
                self.statistics.late_or_repeated_packets.saturating_add(1);
            return;
        }
        let std::collections::btree_map::Entry::Vacant(slot) = self.packets.entry(sequence) else {
            self.statistics.late_or_repeated_packets =
                self.statistics.late_or_repeated_packets.saturating_add(1);
            return;
        };
        slot.insert(packet.payload);
        self.candidate = None;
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
                    self.record_silent_sample();
                    return;
                }
                let start = if self.recovering {
                    self.recovery_start()
                } else {
                    self.contiguous_start(PREROLL_PACKETS).or_else(|| {
                        (self.startup_wait_samples >= STARTUP_WAIT_SAMPLES)
                            .then(|| self.recovery_start())
                            .flatten()
                    })
                };
                let Some(first) = start else {
                    self.last_sample = [0.0; 2];
                    self.record_silent_sample();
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
            if self.silent_samples > 0 {
                let duration = Self::samples_to_millis(self.silent_samples);
                self.statistics.last_recovery_ms = Some(duration);
                self.statistics.longest_recovery_ms =
                    self.statistics.longest_recovery_ms.max(Some(duration));
                self.silent_samples = 0;
            }
            self.recovering = false;
            self.concealed = 0;
            self.last = Some(payload.clone());
            payload
        } else if let Some(last) = &self.last {
            self.concealed += 1;
            self.statistics.concealed_packets = self.statistics.concealed_packets.saturating_add(1);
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

    fn record_silent_sample(&mut self) {
        if self.played_through.is_none()
            && !self.packets.is_empty()
            && self.startup_wait_samples < STARTUP_WAIT_SAMPLES
        {
            self.startup_wait_samples += 1;
            if self.startup_wait_samples == STARTUP_WAIT_SAMPLES {
                self.needs_preroll_check = true;
            }
        }
        if self.recovering && self.played_through.is_some() {
            if self.silent_samples == 0 {
                self.statistics.underruns = self.statistics.underruns.saturating_add(1);
            }
            self.silent_samples = self.silent_samples.saturating_add(1);
        }
    }

    fn samples_to_millis(samples: u64) -> u64 {
        samples.div_ceil(u64::from(SAMPLE_RATE / 1_000))
    }

    fn statistics(&self) -> Option<ScreenAudioStatistics> {
        self.played_through.map(|_| ScreenAudioStatistics {
            current_gap_ms: Self::samples_to_millis(self.silent_samples),
            ..self.statistics
        })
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

    fn recovery_start(&self) -> Option<u64> {
        // A few holes in a short run can already be concealed. Requiring a
        // completely intact run here can keep muting an otherwise playable stream.
        let mut tail = self.packets.keys().skip(RECOVERY_PACKETS - 1);
        self.packets.keys().copied().find(|first| {
            tail.next()
                .is_some_and(|last| last.saturating_sub(*first) < RECOVERY_SPAN_PACKETS)
        })
    }
}
