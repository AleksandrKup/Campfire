pub use super::replay::{
    compare_local_voice_preroll_replay,
    same_arrivals_preserve_steady_playback_and_resume_a_contiguous_burst_sooner,
    same_arrivals_resume_after_the_missing_prefix_frame_arrives,
};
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
    assert_eq!(play(&mut buffer, reordered), Some(0.0));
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
    assert_eq!(
        play(&mut buffer, start + Duration::from_millis(1300)),
        Some(0.5)
    );
    assert_eq!(buffer.concealed_frames, 0);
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
pub fn low_jitter_does_not_trim_a_short_batch_before_the_output_reads_it() {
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
pub fn a_backlog_drains_toward_forty_ms_without_losing_a_packet() {
    use crate::voice_codec::{FRAME_SAMPLES, SAMPLE_RATE};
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
