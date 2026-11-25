use super::*;
use std::time::Duration;

pub use super::replay::{
    compare_local_voice_preroll_replay,
    same_arrivals_preserve_steady_playback_and_resume_a_contiguous_burst_sooner,
    same_arrivals_resume_after_the_missing_prefix_frame_arrives,
};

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
pub fn playout_statistics_separate_concealment_and_packets_arriving_too_late() {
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

pub fn ready_preroll_plays_a_buffered_burst_without_another_wait() {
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
pub fn ready_preroll_keeps_the_reorder_wait_until_the_gap_is_filled() {
    let start = Instant::now();
    let mut buffer = VoiceBuffer::default();
    for sequence in [0, 2, 3, 4, 5] {
        buffer.insert(sequence, packet(sequence as f32 / 10.0), start);
    }
    assert!(play(&mut buffer, start).is_none());
    let reordered = start + PACKET_DURATION;
    buffer.insert(1, packet(0.1), reordered);
    assert_eq!(play(&mut buffer, reordered), Some(0.1));
}
pub fn ready_preroll_is_rechecked_when_trimming_replaces_the_queued_frames() {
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
pub fn an_old_packet_cannot_replay_after_an_empty_queue() {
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
pub fn a_pause_in_transmission_does_not_inflate_the_next_buffering_period() {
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
pub fn reorders_before_playout_and_discards_duplicates_and_late_packets() {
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
pub fn a_missing_packet_occupies_one_slot_and_a_gap_stays_bounded() {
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
pub fn a_long_loss_burst_cannot_delay_the_newest_packet_for_seconds() {
    let start = Instant::now();
    let mut buffer = VoiceBuffer::default();
    buffer.insert(0, packet(0.1), start);
    buffer.insert(64, packet(0.5), start + Duration::from_millis(1280));
    let mut recovered = false;
    for offset in 0..4 {
        let output = play(
            &mut buffer,
            start + Duration::from_millis(1300 + offset * 20),
        )
        .unwrap();
        recovered |= output == 0.5;
    }
    assert!(recovered);
}
pub fn burst_backlog_is_bounded_and_jitter_increases_rebuffer_delay() {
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
