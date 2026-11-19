use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub const VOICE_PACKET_SAMPLES: usize = 320;
const PACKET_DURATION: Duration = Duration::from_millis(20);
const MIN_BUFFER_PACKETS: u32 = 2;
const MAX_BUFFER_PACKETS: u32 = 8;
const MAX_SEQUENCE_GAP: u64 = 128;

/// Bounded playout queue for existing 20 ms PCM voice packets. Arrival jitter
/// changes the next buffering period; packets already due are never replayed.
#[derive(Default)]
pub struct VoiceBuffer {
    packets: BTreeMap<u64, Vec<[f32; 2]>>,
    next_sequence: Option<u64>,
    exhausted: bool,
    started: bool,
    has_played: bool,
    buffering_since: Option<Instant>,
    last_arrival: Option<(u64, Instant)>,
    jitter_seconds: f64,
}
impl VoiceBuffer {
    fn target_packets(&self) -> usize {
        let minimum = f64::from(MIN_BUFFER_PACKETS);
        (minimum + (4.0 * self.jitter_seconds / PACKET_DURATION.as_secs_f64()).round())
            .clamp(minimum, f64::from(MAX_BUFFER_PACKETS)) as usize
    }
    pub fn insert(&mut self, sequence: u64, samples: Vec<[f32; 2]>, arrival: Instant) {
        if samples.len() != VOICE_PACKET_SAMPLES || self.exhausted {
            return;
        }
        if let Some(expected) = self.next_sequence {
            if sequence < expected {
                if self.has_played || expected - sequence > MAX_SEQUENCE_GAP {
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
        self.packets.insert(sequence, samples);
        let maximum_packets = self.target_packets() + 2;
        // Bound sequence distance too: a single future packet after a long
        // loss burst must not cause seconds of synthesized silence.
        if let Some((&newest, _)) = self.packets.last_key_value() {
            let oldest_allowed = newest.saturating_sub(maximum_packets as u64 - 1);
            if self.next_sequence.is_some_and(|next| next < oldest_allowed) {
                self.next_sequence = Some(oldest_allowed);
                self.packets
                    .retain(|sequence, _| *sequence >= oldest_allowed);
            }
        }
        while self.packets.len() > maximum_packets {
            self.packets.pop_first();
            self.next_sequence = self
                .packets
                .first_key_value()
                .map(|(&sequence, _)| sequence);
        }
    }
    pub fn pop_packet(&mut self, now: Instant) -> Option<Vec<[f32; 2]>> {
        if self.packets.is_empty() {
            self.started = false;
            self.buffering_since = None;
            return None;
        }
        if !self.started {
            let buffering_since = self.buffering_since?;
            let delay = PACKET_DURATION * self.target_packets() as u32;
            if now.saturating_duration_since(buffering_since) < delay {
                return None;
            }
            self.started = true;
        }
        let expected = self.next_sequence?;
        self.has_played = true;
        let packet = self
            .packets
            .remove(&expected)
            .unwrap_or_else(|| vec![[0.0; 2]; VOICE_PACKET_SAMPLES]);
        self.next_sequence = expected.checked_add(1);
        self.exhausted = self.next_sequence.is_none();
        Some(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packet(value: f32) -> Vec<[f32; 2]> {
        vec![[value; 2]; VOICE_PACKET_SAMPLES]
    }
    #[test]
    fn an_old_packet_cannot_replay_after_an_empty_queue() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(1, packet(0.2), start);
        buffer.insert(0, packet(0.1), start + Duration::from_millis(10));
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(40))
                .unwrap()[0],
            [0.1; 2]
        );
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(60))
                .unwrap()[0],
            [0.2; 2]
        );
        assert!(
            buffer
                .pop_packet(start + Duration::from_millis(80))
                .is_none()
        );
        buffer.insert(0, packet(0.9), start + Duration::from_millis(90));
        assert!(
            buffer
                .pop_packet(start + Duration::from_millis(150))
                .is_none()
        );
        buffer.insert(2, packet(0.3), start + Duration::from_millis(200));
        assert!(
            buffer
                .pop_packet(start + Duration::from_millis(239))
                .is_none()
        );
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(400))
                .unwrap()[0],
            [0.3; 2]
        );
    }
    #[test]
    fn a_pause_in_transmission_does_not_inflate_the_next_buffering_period() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        buffer.insert(1, packet(0.2), start + Duration::from_millis(120));
        assert!(buffer.target_packets() > MIN_BUFFER_PACKETS as usize);
        assert!(
            buffer
                .pop_packet(start + Duration::from_millis(140))
                .is_some()
        );
        assert!(
            buffer
                .pop_packet(start + Duration::from_millis(160))
                .is_some()
        );
        assert!(
            buffer
                .pop_packet(start + Duration::from_millis(180))
                .is_none()
        );

        let resumed = start + Duration::from_secs(2);
        buffer.insert(1, packet(0.9), resumed);
        buffer.insert(2, packet(0.3), resumed);
        buffer.insert(3, packet(0.4), resumed + PACKET_DURATION);
        let minimum_delay = PACKET_DURATION * MIN_BUFFER_PACKETS;
        assert!(
            buffer
                .pop_packet(resumed + minimum_delay - Duration::from_millis(1))
                .is_none()
        );
        assert_eq!(
            buffer.pop_packet(resumed + minimum_delay).unwrap()[0],
            [0.3; 2]
        );
        assert_eq!(
            buffer
                .pop_packet(resumed + minimum_delay + PACKET_DURATION)
                .unwrap()[0],
            [0.4; 2]
        );
    }
    #[test]
    fn reorders_before_playout_and_discards_duplicates_and_late_packets() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        assert!(
            buffer
                .pop_packet(start + Duration::from_millis(39))
                .is_none()
        );
        buffer.insert(2, packet(0.3), start + Duration::from_millis(40));
        buffer.insert(1, packet(0.2), start + Duration::from_millis(45));
        buffer.insert(1, packet(0.9), start + Duration::from_millis(46));
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(60))
                .unwrap()[0],
            [0.1; 2]
        );
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(80))
                .unwrap()[0],
            [0.2; 2]
        );
        buffer.insert(0, packet(0.9), start + Duration::from_millis(90));
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(100))
                .unwrap()[0],
            [0.3; 2]
        );
        assert!(
            buffer
                .pop_packet(start + Duration::from_millis(120))
                .is_none()
        );
    }
    #[test]
    fn lost_packet_is_silence_and_a_gap_cannot_overflow_or_grow_without_bound() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        buffer.insert(2, packet(0.3), start + Duration::from_millis(40));
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(40))
                .unwrap()[0],
            [0.1; 2]
        );
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(60))
                .unwrap()[0],
            [0.0; 2]
        );
        assert_eq!(
            buffer
                .pop_packet(start + Duration::from_millis(80))
                .unwrap()[0],
            [0.3; 2]
        );
        buffer.insert(u64::MAX, packet(0.5), start + Duration::from_secs(1));
        assert_eq!(
            buffer.pop_packet(start + Duration::from_secs(2)).unwrap()[0],
            [0.5; 2]
        );
        buffer.insert(0, packet(0.9), start + Duration::from_secs(3));
        assert!(buffer.pop_packet(start + Duration::from_secs(4)).is_none());
    }
    #[test]
    fn a_long_loss_burst_cannot_delay_the_newest_packet_for_seconds() {
        let start = Instant::now();
        let mut buffer = VoiceBuffer::default();
        buffer.insert(0, packet(0.1), start);
        buffer.insert(64, packet(0.5), start + Duration::from_millis(1280));
        let mut recovered = false;
        for offset in 0..4 {
            let output = buffer
                .pop_packet(start + Duration::from_millis(1300 + offset * 20))
                .unwrap();
            recovered |= output[0] == [0.5; 2];
        }
        assert!(recovered);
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
        assert!(buffer.pop_packet(start + Duration::from_secs(2)).is_some());
        assert!(buffer.next_sequence.unwrap() > 980);
    }
}
