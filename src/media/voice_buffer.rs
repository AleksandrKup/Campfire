use bytes::Bytes;
use std::{collections::BTreeMap, time::Instant};

use crate::media::voice_codec::FRAME_DURATION as PACKET_DURATION;
const MIN_BUFFER_PACKETS: u32 = 2;
const MAX_BUFFER_PACKETS: u32 = 8;
const MAX_QUEUED_PACKETS: usize = MAX_BUFFER_PACKETS as usize + 2;
const MAX_SEQUENCE_GAP: u64 = 128;

mod compaction;

#[cfg(test)]
mod replay;

/// Bounded playout queue for 20 ms Opus voice packets. Arrival jitter
/// changes the next buffering period; packets already due are never replayed.
#[derive(Default)]
pub struct VoiceBuffer {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct VoicePlayoutStatistics {
    pub jitter_ms: u16,
    pub target_buffer_ms: u16,
    pub queued_ms: u16,
    pub late_packets: u64,
    pub concealed_frames: u64,
    pub trimmed_packets: u64,
}
pub struct Playout {
    pub sequence: u64,
    pub payload: Option<Bytes>,
}
impl VoiceBuffer {
    pub(super) fn shorten_decoded(
        &mut self,
        samples: &mut [f32; crate::media::voice_codec::FRAME_SAMPLES],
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn packet(value: f32) -> Bytes {
        Bytes::copy_from_slice(&value.to_le_bytes())
    }
    fn play(buffer: &mut VoiceBuffer, now: Instant) -> Option<f32> {
        buffer.pop_packet(now).map(|frame| {
            frame.payload.map_or(0.0, |payload| {
                f32::from_le_bytes(payload[..].try_into().unwrap())
            })
        })
    }
    #[test]
    fn playout_statistics_separate_concealment_and_packets_arriving_too_late() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        for sequence in [0, 2, 3] {
            buffer.insert(
                sequence,
                packet(0.25),
                start + PACKET_DURATION * sequence as u32,
            );
        }
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(60)),
            Some(0.25)
        );
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(80)),
            Some(0.0)
        );
        buffer.insert(1, packet(0.25), start + Duration::from_millis(90));
        let statistics = buffer
            .statistics(start + Duration::from_millis(100))
            .unwrap();
        assert_eq!(statistics.concealed_frames, 1);
        assert_eq!(statistics.late_packets, 1);
        assert_eq!(statistics.queued_ms, 40);
        assert!(buffer.statistics(start + Duration::from_secs(3)).is_none());
    }

    #[test]
    fn ready_preroll_plays_a_buffered_burst_without_another_wait() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        buffer.insert(1, packet(0.2), start + PACKET_DURATION);
        assert!(play(&mut buffer, start + Duration::from_millis(39)).is_none());
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(40)),
            Some(0.1)
        );
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(60)),
            Some(0.2)
        );
        assert!(play(&mut buffer, start + Duration::from_millis(80)).is_none());

        let resumed = start + Duration::from_secs(1);
        for sequence in 2..12 {
            buffer.insert(sequence, packet(0.3), resumed);
        }
        assert_eq!(play(&mut buffer, resumed), Some(0.3));
        assert_eq!(play(&mut buffer, resumed + PACKET_DURATION), Some(0.3));
    }
    #[test]
    fn ready_preroll_keeps_the_reorder_wait_until_the_gap_is_filled() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        for sequence in [0, 2, 3, 4, 5] {
            buffer.insert(sequence, packet(sequence as f32 / 10.0), start);
        }
        assert!(play(&mut buffer, start).is_none());
        let reordered = start + PACKET_DURATION;
        buffer.insert(1, packet(0.1), reordered);
        assert_eq!(play(&mut buffer, reordered), Some(0.0));
    }
    #[test]
    fn ready_preroll_is_rechecked_when_trimming_replaces_the_queued_frames() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        for sequence in 0..3 {
            buffer.insert(sequence, packet(0.1), start);
        }
        // The new future frame replaces that ready prefix with a sparse queue.
        buffer.insert(10, packet(0.2), start);
        assert!(play(&mut buffer, start).is_none());
        assert!(play(&mut buffer, start + PACKET_DURATION * MAX_BUFFER_PACKETS).is_some());
    }
    #[test]
    fn an_old_packet_cannot_replay_after_an_empty_queue() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(1, packet(0.2), start);
        buffer.insert(0, packet(0.1), start + Duration::from_millis(10));
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(40)).unwrap(),
            0.1
        );
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(60)).unwrap(),
            0.2
        );
        assert!(play(&mut buffer, start + Duration::from_millis(80)).is_none());
        buffer.insert(0, packet(0.9), start + Duration::from_millis(90));
        assert!(play(&mut buffer, start + Duration::from_millis(150)).is_none());
        buffer.insert(2, packet(0.3), start + Duration::from_millis(200));
        assert!(play(&mut buffer, start + Duration::from_millis(239)).is_none());
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(400)).unwrap(),
            0.3
        );
    }
    #[test]
    fn a_pause_in_transmission_does_not_inflate_the_next_buffering_period() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        buffer.insert(1, packet(0.2), start + Duration::from_millis(120));
        assert!(buffer.target_packets() > MIN_BUFFER_PACKETS as usize);
        assert!(play(&mut buffer, start + Duration::from_millis(140)).is_some());
        assert!(play(&mut buffer, start + Duration::from_millis(160)).is_some());
        assert!(play(&mut buffer, start + Duration::from_millis(180)).is_none());

        let resumed = start + Duration::from_secs(2);
        buffer.insert(1, packet(0.9), resumed);
        buffer.insert(2, packet(0.3), resumed);
        buffer.insert(3, packet(0.4), resumed + PACKET_DURATION);
        let minimum_delay = PACKET_DURATION * MIN_BUFFER_PACKETS;
        assert!(
            play(
                &mut buffer,
                resumed + minimum_delay - Duration::from_millis(1)
            )
            .is_none()
        );
        assert_eq!(play(&mut buffer, resumed + minimum_delay).unwrap(), 0.3);
        assert_eq!(
            play(&mut buffer, resumed + minimum_delay + PACKET_DURATION).unwrap(),
            0.4
        );
    }
    #[test]
    fn reorders_before_playout_and_discards_duplicates_and_late_packets() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        assert!(play(&mut buffer, start + Duration::from_millis(39)).is_none());
        buffer.insert(2, packet(0.3), start + Duration::from_millis(40));
        buffer.insert(1, packet(0.2), start + Duration::from_millis(45));
        buffer.insert(1, packet(0.9), start + Duration::from_millis(46));
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(60)).unwrap(),
            0.1
        );
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(80)).unwrap(),
            0.2
        );
        buffer.insert(0, packet(0.9), start + Duration::from_millis(90));
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(100)).unwrap(),
            0.3
        );
        assert!(play(&mut buffer, start + Duration::from_millis(120)).is_none());
    }
    #[test]
    fn a_missing_packet_occupies_one_slot_and_a_gap_stays_bounded() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        buffer.insert(2, packet(0.3), start + Duration::from_millis(40));
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(40)).unwrap(),
            0.1
        );
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(60)).unwrap(),
            0.0
        );
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(80)).unwrap(),
            0.3
        );
        buffer.insert(u64::MAX, packet(0.5), start + Duration::from_secs(1));
        assert_eq!(
            play(&mut buffer, start + Duration::from_secs(2)).unwrap(),
            0.5
        );
        buffer.insert(0, packet(0.9), start + Duration::from_secs(3));
        assert!(play(&mut buffer, start + Duration::from_secs(4)).is_none());
    }
    #[test]
    fn a_long_loss_burst_cannot_delay_the_newest_packet_for_seconds() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        buffer.insert(64, packet(0.5), start + Duration::from_millis(1280));
        assert_eq!(
            play(&mut buffer, start + Duration::from_millis(1300)),
            Some(0.5)
        );
        assert_eq!(buffer.concealed_frames, 0);
    }
    #[test]
    fn burst_backlog_is_bounded_and_jitter_increases_rebuffer_delay() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        buffer.insert(1, packet(0.1), start + Duration::from_millis(20));
        buffer.insert(2, packet(0.1), start + Duration::from_millis(140));
        assert!(buffer.target_packets() > 2);
        assert!(buffer.target_packets() <= 8);
        for sequence in 3..1000 {
            buffer.insert(sequence, packet(0.1), start + Duration::from_millis(140));
        }
        assert!(buffer.packets.len() <= 10);
        assert!(play(&mut buffer, start + Duration::from_secs(2)).is_some());
        assert!(buffer.next_sequence.unwrap() > 980);
    }

    #[test]
    fn low_jitter_does_not_trim_a_short_batch_before_the_output_reads_it() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        for sequence in 0..6 {
            buffer.insert(
                sequence,
                packet(sequence as f32),
                start + PACKET_DURATION * sequence as u32,
            );
        }
        assert_eq!(buffer.target_packets(), 2);
        assert_eq!(buffer.trimmed_packets, 0);
        assert_eq!(play(&mut buffer, start + PACKET_DURATION * 6), Some(0.0));
    }

    #[test]
    fn a_backlog_drains_toward_forty_ms_without_losing_a_packet() {
        use crate::media::voice_codec::{FRAME_SAMPLES, SAMPLE_RATE};
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        let mut arrived = 0_u64;
        let mut output = 8 * FRAME_SAMPLES as u64;
        let mut last_sequence = None;
        while output < u64::from(SAMPLE_RATE) * 6 {
            while arrived * FRAME_SAMPLES as u64 <= output {
                buffer.insert(
                    arrived,
                    packet(0.1),
                    start + PACKET_DURATION * arrived as u32,
                );
                arrived += 1;
            }
            let now = start + Duration::from_secs_f64(output as f64 / f64::from(SAMPLE_RATE));
            let frame = buffer
                .pop_packet(now)
                .expect("a continuous stream must stay primed");
            assert!(frame.payload.is_some());
            assert_eq!(
                frame.sequence,
                last_sequence.map_or(0, |previous| previous + 1)
            );
            last_sequence = Some(frame.sequence);
            let mut samples = std::array::from_fn(|index| {
                (std::f32::consts::TAU * (index % 480) as f32 / 480.0).sin()
            });
            output += buffer.shorten_decoded(&mut samples, true) as u64;
        }
        assert_eq!(buffer.target_packets(), 2);
        // In addition to the queued packets, the receiver is playing one.
        assert!((1..=2).contains(&buffer.packets.len()));
        assert_eq!(buffer.trimmed_packets, 0);
        assert_eq!(buffer.concealed_frames, 0);
    }
}
