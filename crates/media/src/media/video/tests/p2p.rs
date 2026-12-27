use crate::media::video::{EncodedVideoPacket, Player, StreamStatistics, VideoEncoder};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use campfire_networking::room::{self, Command, Event, RoomHandle};
use moq_video::{Frame, I420, Size, Surface};
use std::{
    fs,
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};

const WIDTH: u32 = 3840;
const HEIGHT: u32 = 2160;
const FRAME_RATE: u32 = 60;
const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);
const SETUP_TIMEOUT: Duration = Duration::from_secs(12);
const BURST_START: u64 = 45;
const BURST_END: u64 = 75;
const RECOVERY_TIMEOUT: Duration = Duration::from_secs(2);

struct FramePacer {
    next_frame: Instant,
}

impl FramePacer {
    fn deadline(&mut self, now: Instant) -> Instant {
        if now.saturating_duration_since(self.next_frame) >= FRAME_INTERVAL {
            self.next_frame = now;
        }
        let deadline = self.next_frame;
        self.next_frame += FRAME_INTERVAL;
        deadline
    }

    fn wait(&mut self) {
        let deadline = self.deadline(Instant::now());
        thread::sleep(deadline.saturating_duration_since(Instant::now()));
    }
}

pub fn pacer_skips_missed_intervals_after_an_encoder_stall() {
    let start = Instant::now();
    let mut pacer = FramePacer { next_frame: start };
    assert_eq!(pacer.deadline(start), start);
    let slightly_late = start + FRAME_INTERVAL + Duration::from_millis(2);
    assert_eq!(pacer.deadline(slightly_late), start + FRAME_INTERVAL);

    let after_stall = start + Duration::from_millis(1_200);
    assert_eq!(pacer.deadline(after_stall), after_stall);
    assert_eq!(
        pacer.deadline(after_stall + Duration::from_millis(1)),
        after_stall + FRAME_INTERVAL,
    );
}

struct ReceiveBurst {
    released_at: Instant,
    decoded_before: u64,
    released_packets: u64,
    queue_drops: u64,
    fresh_keyframe_timestamp: Option<u64>,
    recovered_after: Option<Duration>,
    first_live_frame: Option<(u64, Duration)>,
}

impl ReceiveBurst {
    fn release(player: &Player, packets: &mut Vec<Bytes>) -> Self {
        let released_at = Instant::now();
        let decoded_before = player.stats.frames.load(Ordering::Relaxed);
        let drops_before = player.stats.queue_skipped.load(Ordering::Relaxed);
        let released_packets = packets.len() as u64;
        for packet in packets.drain(..) {
            player.submit(packet);
        }
        let queue_drops = player.stats.queue_skipped.load(Ordering::Relaxed) - drops_before;
        Self {
            released_at,
            decoded_before,
            released_packets,
            queue_drops,
            fresh_keyframe_timestamp: None,
            recovered_after: None,
            first_live_frame: None,
        }
    }

    fn observe(&mut self, decoded: u64) {
        // This requires continued output beyond what the buffered burst could produce.
        if self.fresh_keyframe_timestamp.is_some()
            && self.recovered_after.is_none()
            && decoded > self.decoded_before + self.released_packets
        {
            self.recovered_after = Some(self.released_at.elapsed());
        }
    }

    fn observe_playout(&mut self, frame: &crate::media::video::DecodedVideoFrame) {
        let first_live_timestamp = BURST_END * 1_000_000 / u64::from(FRAME_RATE);
        if self.first_live_frame.is_none() && frame.timestamp_us >= first_live_timestamp {
            self.first_live_frame = Some((frame.timestamp_us, self.released_at.elapsed()));
        }
    }
}

#[derive(Default)]
struct Reception {
    packets: u64,
    burst: Option<ReceiveBurst>,
}

pub(super) fn verify_steady_delivery() -> Result<()> {
    let frame_count = 180;
    let (stats, received) = run_fixture(frame_count, false)?;
    let decoded = stats.frames.load(Ordering::Relaxed);
    let fps = stats.frames_per_second.load(Ordering::Relaxed);
    eprintln!(
        "4K60 P2P: {} packets received, {decoded}/{frame_count} frames decoded, {fps} fps, {} queue drops, {} late drops, {} keyframe skips, {} decode errors",
        received.packets,
        stats.queue_skipped.load(Ordering::Relaxed),
        stats.late_skipped.load(Ordering::Relaxed),
        stats.keyframe_skipped.load(Ordering::Relaxed),
        stats.decode_errors.load(Ordering::Relaxed),
    );
    ensure!(
        decoded >= 175,
        "Too many frames lost in the local P2P stream: {decoded}"
    );
    Ok(())
}

pub(super) fn verify_burst_recovery() -> Result<()> {
    let (stats, received) = run_fixture(240, true)?;
    let burst = received.burst.context("The receive burst did not occur")?;
    ensure!(
        burst.decoded_before >= 30,
        "The decoder did not establish steady playback, {} frames before burst, {} queue drops, {} late drops, {} keyframe skips, {} decode errors in total",
        burst.decoded_before,
        stats.queue_skipped.load(Ordering::Relaxed),
        stats.late_skipped.load(Ordering::Relaxed),
        stats.keyframe_skipped.load(Ordering::Relaxed),
        stats.decode_errors.load(Ordering::Relaxed),
    );
    ensure!(
        burst.released_packets == BURST_END - BURST_START,
        "The burst was incomplete"
    );
    ensure!(
        burst.queue_drops > 0,
        "The receive burst did not overload the decoder queue"
    );
    let recovered = burst
        .recovered_after
        .context("No sustained recovery after a fresh keyframe")?;
    let (first_live_timestamp, first_live_delay) = burst
        .first_live_frame
        .context("No displayable frame from after the burst")?;
    let next_keyframe = burst
        .fresh_keyframe_timestamp
        .context("No keyframe after the burst")?;
    ensure!(
        first_live_timestamp < next_keyframe,
        "The queue missed the keyframe within the burst and waited for {next_keyframe} µs"
    );
    let decoded = stats.frames.load(Ordering::Relaxed);
    eprintln!(
        "4K60 P2P recovery: {} packets received, {} packets released together, {} queue drops during burst, {decoded} frames decoded, first live frame at {first_live_timestamp} µs after {:.0} ms, sustained recovery in {:.0} ms",
        received.packets,
        burst.released_packets,
        burst.queue_drops,
        first_live_delay.as_secs_f64() * 1000.0,
        recovered.as_secs_f64() * 1000.0,
    );
    ensure!(recovered <= RECOVERY_TIMEOUT, "Recovery took {recovered:?}");
    ensure!(
        stats.decode_errors.load(Ordering::Relaxed) == 0,
        "The decoder reported errors after the burst"
    );
    Ok(())
}

fn run_fixture(
    frame_count: u64,
    simulate_burst: bool,
) -> Result<(Arc<StreamStatistics>, Reception)> {
    let fixture_parent = campfire_networking::test_support::test_fixture_root();
    let root = fixture_parent.join(format!(
        "video-e2e-{}",
        campfire_infrastructure::random_id()
    ));
    let host_settings = root.join("Host/DataCampfire/Settings");
    let viewer_settings = root.join("Viewer/DataCampfire/Settings");
    let (host, viewer) = joined_video_room(host_settings, viewer_settings)?;

    let player = Player::new();
    let stats = player.stats.clone();
    let (stop_sender, stop_receiver) = mpsc::channel::<()>();
    let receiver = thread::spawn(move || {
        let received = receive_video(&viewer, player, stop_receiver, simulate_burst);
        viewer.stop_and_wait()?;
        received
    });
    let sent = send_video(&host, frame_count);
    if sent.is_ok() {
        let deadline = Instant::now() + Duration::from_secs(3);
        while stats.frames.load(Ordering::Relaxed) < frame_count && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
    }
    drop(stop_sender);
    let received = receiver
        .join()
        .map_err(|_| anyhow::anyhow!("Video receiver panicked"))?;
    host.stop_and_wait()?;
    drop(host);
    let root = root.canonicalize()?;
    let fixture_parent = fixture_parent.canonicalize()?;
    ensure!(
        root != fixture_parent && root.starts_with(&fixture_parent),
        "Video fixture directory escaped target"
    );
    fs::remove_dir_all(root)?;
    sent?;
    let received = received?;
    ensure!(
        (
            stats.width.load(Ordering::Relaxed),
            stats.height.load(Ordering::Relaxed)
        ) == (u64::from(WIDTH), u64::from(HEIGHT)),
        "The decoder did not preserve the native 4K resolution"
    );
    Ok((stats, received))
}

fn send_video(host: &RoomHandle, frame_count: u64) -> Result<()> {
    let size = Size::new(WIDTH, HEIGHT);
    let mut pixels = vec![128; I420::len(size)?];
    for (index, pixel) in pixels[..(WIDTH * HEIGHT) as usize].iter_mut().enumerate() {
        *pixel = ((index / WIDTH as usize + index % WIDTH as usize) % 200 + 16) as u8;
    }
    let mut frame = Frame::new(
        Surface::I420(I420::new(size, pixels)?),
        moq_net::Timestamp::ZERO,
    );
    let mut encoder = VideoEncoder::new(WIDTH, HEIGHT, FRAME_RATE, 40_000_000)?;
    let mut pacer = FramePacer {
        next_frame: Instant::now(),
    };
    for frame_index in 0..frame_count {
        pacer.wait();
        frame.timestamp =
            moq_net::Timestamp::from_micros(frame_index * 1_000_000 / u64::from(FRAME_RATE))?;
        for packet in encoder.encode(&frame)? {
            host.screen.blocking_send(packet.into())?;
        }
    }
    for packet in encoder.flush()? {
        host.screen.blocking_send(packet.into())?;
    }
    Ok(())
}

fn receive_video(
    viewer: &RoomHandle,
    player: Player,
    stop: mpsc::Receiver<()>,
    simulate_burst: bool,
) -> Result<Reception> {
    let mut received = Reception::default();
    let mut buffered = Vec::new();
    while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        if let Ok((_, bytes)) = viewer.screen_events.recv_timeout(Duration::from_millis(20)) {
            received.packets += 1;
            if simulate_burst {
                let packet = EncodedVideoPacket::parse(bytes.clone())?;
                if (BURST_START..BURST_END).contains(&packet.sequence) {
                    buffered.push(bytes);
                    if packet.sequence == BURST_END - 1 {
                        received.burst = Some(ReceiveBurst::release(&player, &mut buffered));
                    }
                    continue;
                }
                if packet.sequence >= BURST_END
                    && packet.keyframe
                    && let Some(burst) = &mut received.burst
                {
                    burst
                        .fresh_keyframe_timestamp
                        .get_or_insert(packet.timestamp);
                }
            }
            player.submit(bytes);
        }
        if let Some(burst) = &mut received.burst {
            burst.observe(player.stats.frames.load(Ordering::Relaxed));
            if let Some(frame) = player.take_latest() {
                burst.observe_playout(&frame);
            }
        }
        while let Ok(error) = player.errors.try_recv() {
            eprintln!("P2P player: {error}");
        }
    }
    Ok(received)
}

fn joined_video_room(
    host_settings: std::path::PathBuf,
    viewer_settings: std::path::PathBuf,
) -> Result<(RoomHandle, RoomHandle)> {
    let (host, _, mut viewers) = subscribed_viewers(host_settings, [viewer_settings])?;
    Ok((host, viewers.pop().context("Missing fixture viewer")?))
}

fn subscribed_viewers(
    host_settings: std::path::PathBuf,
    settings: impl IntoIterator<Item = std::path::PathBuf>,
) -> Result<(RoomHandle, String, Vec<RoomHandle>)> {
    fs::create_dir_all(&host_settings)?;
    let host =
        room::start_automatically_approved_fixture(host_settings, "Video host".into(), None, true);
    let deadline = Instant::now() + SETUP_TIMEOUT;
    let invite = loop {
        let event = host
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .context("Video host did not open the fixture room")?;
        if let Event::Ready { invite, .. } = event {
            break invite;
        }
    };
    let host_id = invite.host.id.to_string();
    let mut viewers = Vec::new();
    for viewer_settings in settings {
        fs::create_dir_all(&viewer_settings)?;
        let viewer = room::start_automatically_approved_fixture(
            viewer_settings,
            "Video viewer".into(),
            Some(invite.clone()),
            true,
        );
        let deadline = Instant::now() + SETUP_TIMEOUT;
        loop {
            let event = viewer
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .context("Video viewer did not join the fixture room")?;
            if let Event::Members(members) = event
                && members
                    .iter()
                    .any(|member| member.address.id == invite.host.id)
            {
                break;
            }
        }
        viewer.commands.blocking_send(Command::Watch {
            peer: host_id.clone(),
            enabled: true,
        })?;
        let deadline = Instant::now() + SETUP_TIMEOUT;
        viewers.push(viewer);
        while host.video_send_pressure.feedback().viewers != viewers.len() {
            ensure!(
                Instant::now() < deadline,
                "The host did not accept the viewer's subscription"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
    Ok((host, host_id, viewers))
}

pub fn two_viewers_decode_without_polling_either_window() -> Result<()> {
    campfire_networking::test_support::validate_ui_fixture_directory()?;
    let parent = campfire_networking::test_support::test_fixture_root();
    let root = parent.join(format!(
        "video-fanout-{}",
        campfire_infrastructure::random_id()
    ));
    let (host, source, viewers) = subscribed_viewers(
        root.join("Host/DataCampfire/Settings"),
        [
            root.join("First/DataCampfire/Settings"),
            root.join("Second/DataCampfire/Settings"),
        ],
    )?;
    let players: Vec<_> = viewers
        .iter()
        .map(|viewer| {
            let player = Player::new();
            viewer.screen_delivery.watch(&source, player.input(), None);
            player
        })
        .collect();
    let checked = (|| -> Result<()> {
        // Launch both private codec processes on a single real IDR. Start the
        // motion measurement only after it was decoded by both recipients.
        send_video(&host, 1)?;
        let ready_by = Instant::now() + SETUP_TIMEOUT;
        while players
            .iter()
            .any(|p| p.stats.frames.load(Ordering::Relaxed) == 0)
        {
            ensure!(
                Instant::now() < ready_by,
                "A viewer did not decode the warmup IDR"
            );
            thread::sleep(Duration::from_millis(5));
        }
        send_video(&host, 180)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while players
            .iter()
            .any(|p| p.stats.frames.load(Ordering::Relaxed) < 181)
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
        for (index, player) in players.iter().enumerate() {
            let decoded = player.stats.frames.load(Ordering::Relaxed) - 1;
            println!(
                "QUIC viewer {} decoded {decoded}/180 before its first UI poll",
                index + 1
            );
            ensure!(decoded >= 175 && player.stats.decode_errors.load(Ordering::Relaxed) == 0);
            ensure!(
                player
                    .take_latest()
                    .is_some_and(|frame| frame.size() == Size::new(WIDTH, HEIGHT))
            );
        }
        Ok(())
    })();
    drop(players);
    for viewer in viewers {
        viewer.stop_and_wait()?;
    }
    host.stop_and_wait()?;
    let root = root.canonicalize()?;
    ensure!(root.parent() == Some(parent.canonicalize()?.as_path()));
    fs::remove_dir_all(root)?;
    checked
}
