use bytes::Bytes;
use std::{collections::BTreeMap, time::Instant};

use crate::voice_codec::FRAME_DURATION as PACKET_DURATION;
const MIN_BUFFER_PACKETS: u32 = 2;
const MAX_BUFFER_PACKETS: u32 = 8;
const MAX_QUEUED_PACKETS: usize = MAX_BUFFER_PACKETS as usize + 2;
const MAX_SEQUENCE_GAP: u64 = 128;

mod compaction;

#[cfg(feature = "test-support")]
mod replay;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;

/// Bounded playout queue for 20 ms Opus voice packets. Arrival jitter
/// changes the next buffering period; packets already due are never replayed.
#[derive(Default)]
pub(crate) struct VoiceBuffer {
    packets: BTreeMap<u64, Bytes>,
    next_sequence: Option<u64>,
    exhausted: bool,
    started: bool,
    contiguous_preroll_ready: bool,
    has_played: bool,
    buffering_since: Option<Instant>,
    last_arrival: Option<(u64, Instant)>,
    jitter_seconds: f64,
    late_packets: u64,
    concealed_frames: u64,
    trimmed_packets: u64,
    compaction: compaction::Compaction,
}

pub use campfire_application::media_statistics::VoicePlayoutStatistics;

pub(crate) struct Playout {
    pub(crate) sequence: u64,
    pub(crate) payload: Option<Bytes>,
}
impl VoiceBuffer {
    pub(super) fn shorten_decoded(
        &mut self,
        samples: &mut [f32; crate::voice_codec::FRAME_SAMPLES],
        received: bool,
    ) -> usize {
        let target = self.target_packets();
        let can_shorten = received
            && self.next_sequence.is_some_and(|next| {
                self.packets.len() >= target
                    && (0..target).all(|offset| {
                        next.checked_add(offset as u64)
                            .is_some_and(|sequence| self.packets.contains_key(&sequence))
                    })
            });
        self.compaction.apply(samples, can_shorten)
    }

    pub(crate) fn statistics(&self, now: Instant) -> Option<VoicePlayoutStatistics> {
        let (_, last_arrival) = self.last_arrival?;
        if now.saturating_duration_since(last_arrival) > std::time::Duration::from_secs(2) {
            return None;
        }
        let duration_ms = PACKET_DURATION.as_millis() as u16;
        Some(VoicePlayoutStatistics {
            jitter_ms: (self.jitter_seconds * 1_000.0).round() as u16,
            target_buffer_ms: self.target_packets() as u16 * duration_ms,
            queued_ms: self.packets.len() as u16 * duration_ms,
            late_packets: self.late_packets,
            concealed_frames: self.concealed_frames,
            trimmed_packets: self.trimmed_packets,
        })
    }

    fn target_packets(&self) -> usize {
        let minimum = f64::from(MIN_BUFFER_PACKETS);
        (minimum + (4.0 * self.jitter_seconds / PACKET_DURATION.as_secs_f64()).round())
            .clamp(minimum, f64::from(MAX_BUFFER_PACKETS)) as usize
    }
    fn has_contiguous_preroll(&self, target_packets: usize) -> bool {
        let Some(expected) = self.next_sequence else {
            return false;
        };
        // Keep the requested preroll behind the frame about to be played.
        // A future packet across a hole cannot replace missing ready speech.
        self.packets.len() > target_packets
            && (0..=target_packets).all(|offset| {
                expected
                    .checked_add(offset as u64)
                    .is_some_and(|sequence| self.packets.contains_key(&sequence))
            })
    }
    pub fn insert(&mut self, sequence: u64, payload: Bytes, arrival: Instant) {
        if self.exhausted {
            return;
        }
        if let Some(expected) = self.next_sequence {
            if sequence < expected {
                if self.has_played || expected - sequence > MAX_SEQUENCE_GAP {
                    self.late_packets = self.late_packets.saturating_add(1);
                    return;
                }
                self.next_sequence = Some(sequence);
            } else if sequence - expected > MAX_SEQUENCE_GAP {
                // Discontinuity: discard queued old speech and start a bounded
                // buffering period instead of inserting seconds of silence.
                *self = Self::default();
            }
        }
        if self.packets.contains_key(&sequence) {
            return;
        }
        if let Some((previous_sequence, previous_arrival)) = self.last_arrival {
            if sequence > previous_sequence {
                let packet_distance = sequence - previous_sequence;
                if packet_distance <= MAX_SEQUENCE_GAP {
                    let arrival_distance = arrival.saturating_duration_since(previous_arrival);
                    // Muting or releasing push-to-talk pauses the sender without
                    // advancing its sequence. A drained queue starts a new talk spurt.
                    if packet_distance == 1
                        && self.buffering_since.is_none()
                        && arrival_distance >= PACKET_DURATION * MAX_BUFFER_PACKETS
                    {
                        self.jitter_seconds = 0.0;
                    } else {
                        let expected_distance =
                            packet_distance as f64 * PACKET_DURATION.as_secs_f64();
                        let variation = (arrival_distance.as_secs_f64() - expected_distance).abs();
                        self.jitter_seconds += (variation - self.jitter_seconds) / 16.0;
                    }
                }
                self.last_arrival = Some((sequence, arrival));
            }
        } else {
            self.last_arrival = Some((sequence, arrival));
        }
        self.next_sequence.get_or_insert(sequence);
        self.buffering_since.get_or_insert(arrival);
        self.packets.insert(sequence, payload);
        let target_packets = self.target_packets();
        // Preroll is a start target. The output device reads in batches, so a
        // drop in measured network jitter must not shrink the live queue.
        // Bound sequence distance too: a single future packet after a long
        // loss burst must not cause seconds of synthesized silence.
        if let Some((&newest, _)) = self.packets.last_key_value() {
            let oldest_allowed = newest.saturating_sub(MAX_QUEUED_PACKETS as u64 - 1);
            if self.next_sequence.is_some_and(|next| next < oldest_allowed) {
                let before = self.packets.len();
                self.packets
                    .retain(|sequence, _| *sequence >= oldest_allowed);
                self.trimmed_packets = self
                    .trimmed_packets
                    .saturating_add((before - self.packets.len()) as u64);
                self.next_sequence = self.packets.first_key_value().map(|(&first, _)| first);
            }
        }
        // The callback may ask for a frame once per output sample while it is
        // buffering. Recompute only when insertion changes this bounded queue.
        self.contiguous_preroll_ready =
            !self.started && self.has_contiguous_preroll(target_packets);
    }
    pub fn pop_packet(&mut self, now: Instant) -> Option<Playout> {
        if self.packets.is_empty() {
            self.started = false;
            self.contiguous_preroll_ready = false;
            self.buffering_since = None;
            return None;
        }
        if !self.started {
            let buffering_since = self.buffering_since?;
            let target_packets = self.target_packets();
            let delay = PACKET_DURATION * target_packets as u32;
            // A delivered burst may already contain the entire preroll. Waiting
            // again would lengthen the dropout and discard more queued speech.
            if now.saturating_duration_since(buffering_since) < delay
                && !self.contiguous_preroll_ready
            {
                return None;
            }
            self.started = true;
            self.contiguous_preroll_ready = false;
        }
        let expected = self.next_sequence?;
        self.has_played = true;
        let payload = self.packets.remove(&expected);
        if payload.is_none() {
            self.concealed_frames = self.concealed_frames.saturating_add(1);
        }
        self.next_sequence = expected.checked_add(1);
        self.exhausted = self.next_sequence.is_none();
        Some(Playout {
            sequence: expected,
            payload,
        })
    }
}
