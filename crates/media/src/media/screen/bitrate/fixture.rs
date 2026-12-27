use super::AdaptiveBitrate;
use crate::media::video::EncodedVideoPacket;
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use campfire_audio::ScreenAudioInput;
use campfire_audio::voice_codec::{FRAME_DURATION, FRAME_SAMPLES, VoiceEncoder, VoiceHeader};
use campfire_audio::voice_wire::{ROUTED_VOICE_HEADER_BYTES, encode_route, parse_route};
use campfire_networking::udp_fixture::{
    LinkMetrics, LinkProfile, VoiceChannel, VoicePacketRoute, VoiceRoute, bind_loopback,
};
use campfire_networking::video_wire::{self, VideoSendPressure};
use iroh::{Endpoint, endpoint::Connection};
use serde::{Deserialize, Serialize};
use std::{
    env,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::{
    sync::broadcast,
    task::{JoinHandle, JoinSet},
    time::{MissedTickBehavior, interval, sleep, timeout},
};

const PROTOCOL: &[u8] = b"campfire/udp-impairment/1";
const VIDEO_FPS: u64 = 60;
const SCREEN_AUDIO_PERIOD: Duration = Duration::from_millis(5);
const SCREEN_AUDIO_SESSION: u64 = 2;
const CONNECT_AND_CLOSE_ROUND_TRIPS: u64 = 8;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct FixtureConfig {
    viewers: usize,
    duration_seconds: u64,
    maximum_video_mbps: u32,
    minimum_video_mbps: u32,
    screen_audio: bool,
    system_socket_defaults: bool,
    link: LinkProfile,
}

impl Default for FixtureConfig {
    fn default() -> Self {
        Self {
            viewers: 2,
            duration_seconds: 10,
            maximum_video_mbps: 5,
            minimum_video_mbps: 0,
            screen_audio: false,
            system_socket_defaults: false,
            link: LinkProfile::default(),
        }
    }
}

impl FixtureConfig {
    fn from_environment() -> Result<Self> {
        let config = match env::var("CAMPFIRE_IMPAIRMENT_CONFIG") {
            Ok(json) => {
                serde_json::from_str(&json).context("Invalid CAMPFIRE_IMPAIRMENT_CONFIG")?
            }
            Err(env::VarError::NotPresent) => Self::default(),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            (1..=16).contains(&config.viewers),
            "Fixture accepts one to sixteen viewers"
        );
        ensure!(
            (1..=30).contains(&config.duration_seconds),
            "Invalid duration_seconds"
        );
        ensure!(
            (1..=100).contains(&config.maximum_video_mbps),
            "Invalid maximum_video_mbps"
        );
        ensure!(
            config.minimum_video_mbps <= config.maximum_video_mbps,
            "The simulated minimum exceeds the manual bitrate"
        );
        config.link.validate()?;
        Ok(config)
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Scenario {
    VoiceOnly,
    FixedVideo,
    AdaptiveVideo,
    AutomaticVideo,
}

#[derive(Serialize)]
struct PeerReport {
    voice_sent: usize,
    voice_received: usize,
    voice_p50_ms: Option<f64>,
    voice_p95_ms: Option<f64>,
    voice_max_gap_ms: Option<f64>,
    voice_max_missing_ms: Option<u64>,
    screen_audio_sent: usize,
    screen_audio_received: usize,
    screen_audio_p50_ms: Option<f64>,
    screen_audio_p95_ms: Option<f64>,
    screen_audio_max_gap_ms: Option<f64>,
    screen_audio_max_missing_ms: Option<u64>,
    video_packets_received: usize,
    video_max_gap_ms: Option<f64>,
    quic_before_load: QuicReport,
    quic_after_drain: QuicReport,
}

#[derive(Serialize)]
struct QuicReport {
    sent_bytes: u64,
    lost_bytes: u64,
    receiver_stop_frames: u64,
    selected_rtt_ms: Option<f64>,
    congestion_window_bytes: Option<u64>,
    bandwidth_estimate_bps: Option<u64>,
}

#[derive(Serialize)]
struct ScenarioReport {
    scenario: Scenario,
    link: LinkMetrics,
    socket_receive_bytes: usize,
    socket_send_bytes: usize,
    delay_samples: u64,
    loss_samples: u64,
    blocked_video_writes: u64,
    final_video_bps_per_viewer: u64,
    video_packets_sent_per_viewer: u64,
    peers: Vec<PeerReport>,
}

struct AudioTimes<T> {
    voice: Vec<T>,
    screen_audio: Vec<T>,
}

struct AudioSummary {
    received: usize,
    p50_ms: Option<f64>,
    p95_ms: Option<f64>,
    max_gap_ms: Option<f64>,
    max_missing_ms: Option<u64>,
}

// Use receive order for spacing, even when the network reorders packets.
// The connection setup and the final drain are outside the measured gaps.
fn max_gap_ms(arrivals: impl Iterator<Item = Instant>) -> Option<f64> {
    let mut previous = None;
    arrivals
        .filter_map(|at| {
            previous
                .replace(at)
                .map(|start| at.saturating_duration_since(start))
        })
        .max()
        .map(|gap| gap.as_secs_f64() * 1000.0)
}

fn audio_summary(
    sent_at: &[Instant],
    mut arrivals: Vec<(usize, Instant)>,
    period: Duration,
) -> AudioSummary {
    let mut seen = vec![false; sent_at.len()];
    arrivals.retain(|(sequence, _)| {
        seen.get_mut(*sequence)
            .is_some_and(|received| !std::mem::replace(received, true))
    });
    let max_gap_ms = max_gap_ms(arrivals.iter().map(|&(_, at)| at));
    // Missing sequences also expose losses before the first or after the last
    // arrival. This is media duration, independent of the playout buffer.
    let max_missing_ms = (!seen.is_empty()).then(|| {
        let longest = seen
            .split(|&received| received)
            .map(<[bool]>::len)
            .max()
            .unwrap_or(0);
        longest as u64 * period.as_millis() as u64
    });
    let mut delays: Vec<_> = arrivals
        .into_iter()
        .map(|(sequence, at)| {
            at.saturating_duration_since(sent_at[sequence])
                .as_secs_f64()
                * 1000.0
        })
        .collect();
    delays.sort_by(f64::total_cmp);
    let percentile = |quantile: f64| {
        let index = (delays.len().saturating_sub(1) as f64 * quantile).ceil() as usize;
        delays.get(index).copied()
    };
    AudioSummary {
        received: delays.len(),
        p50_ms: percentile(0.5),
        p95_ms: percentile(0.95),
        max_gap_ms,
        max_missing_ms,
    }
}

fn viewer_route(index: usize) -> VoicePacketRoute {
    let channel = Some(VoiceChannel::General);
    let publisher = VoiceRoute::from_presence(true, channel, 1);
    let viewer = VoiceRoute::from_presence(true, channel, index as u64 + 2);
    VoicePacketRoute::between(publisher, viewer).expect("fixture peers share a voice channel")
}

fn route_voice(packet: &[u8], route: VoicePacketRoute) -> Bytes {
    let mut bytes = Vec::with_capacity(ROUTED_VOICE_HEADER_BYTES + packet.len());
    bytes.extend_from_slice(&encode_route(route));
    bytes.extend_from_slice(packet);
    bytes.into()
}

fn received_voice(packet: &[u8], expected: VoicePacketRoute) -> Option<VoiceHeader> {
    if parse_route(packet)? != expected {
        return None;
    }
    VoiceHeader::parse(&packet[ROUTED_VOICE_HEADER_BYTES..])
}

struct Viewer {
    endpoint: Endpoint,
    sending: Connection,
    receiving: Connection,
    route: VoicePacketRoute,
    audio: JoinHandle<AudioTimes<(usize, Instant)>>,
    video: JoinHandle<Vec<Instant>>,
}

impl Viewer {
    async fn connect(
        sender: &Endpoint,
        route: VoicePacketRoute,
        video: &broadcast::Sender<Bytes>,
        pressure: Arc<VideoSendPressure>,
        system_socket_defaults: bool,
    ) -> Result<Self> {
        let node = bind_loopback(PROTOCOL, None, system_socket_defaults).await?;
        let endpoint = node.endpoint;
        let accepting = async {
            let incoming = endpoint.accept().await.context("Fixture viewer closed")?;
            Ok::<_, anyhow::Error>(incoming.await?)
        };
        let (sending, receiving) = tokio::try_join!(
            async { Ok(sender.connect(node.address, PROTOCOL).await?) },
            accepting,
        )?;
        let (video_events, packets) = mpsc::sync_channel(64);
        video_wire::send_stream(sending.clone(), video.subscribe(), pressure);
        video_wire::receive(
            receiving.clone(),
            "fixture-publisher".into(),
            |_| true,
            move |_, _| {
                let _ = video_events.try_send(Instant::now());
                false
            },
        );
        let video = tokio::task::spawn_blocking(move || packets.iter().collect());
        let audio = {
            let receiving = receiving.clone();
            tokio::spawn(async move {
                let mut arrivals = AudioTimes {
                    voice: Vec::new(),
                    screen_audio: Vec::new(),
                };
                while let Ok(packet) = receiving.read_datagram().await {
                    let arrival = Instant::now();
                    if let Some(header) = received_voice(&packet, route) {
                        arrivals.voice.push((header.sequence as usize, arrival));
                    } else if ScreenAudioInput::is_packet(&packet)
                        && packet[4..12] == SCREEN_AUDIO_SESSION.to_be_bytes()
                    {
                        let sequence = u64::from_be_bytes(packet[12..20].try_into().unwrap());
                        arrivals.screen_audio.push((sequence as usize, arrival));
                    }
                }
                arrivals
            })
        };
        Ok(Self {
            endpoint,
            sending,
            receiving,
            route,
            audio,
            video,
        })
    }

    fn quic_report(&self) -> QuicReport {
        let statistics = self.sending.stats();
        let selected = self
            .sending
            .paths()
            .iter()
            .find(|path| path.is_selected())
            .map(|path| path.stats());
        QuicReport {
            sent_bytes: statistics.sent_bytes,
            lost_bytes: statistics.lost_bytes,
            receiver_stop_frames: statistics.frame_rx.stop_sending,
            selected_rtt_ms: selected.map(|path| path.rtt.as_secs_f64() * 1000.0),
            congestion_window_bytes: selected.map(|path| path.cwnd),
            bandwidth_estimate_bps: selected.and_then(|path| path.bandwidth_estimate),
        }
    }

    async fn finish(
        self,
        sent_at: &AudioTimes<Instant>,
        quic_before_load: QuicReport,
    ) -> Result<PeerReport> {
        let quic_after_drain = self.quic_report();
        self.receiving.close(0u32.into(), b"fixture complete");
        self.endpoint.close().await;
        let arrivals = self.audio.await?;
        let voice = audio_summary(&sent_at.voice, arrivals.voice, FRAME_DURATION);
        let screen = audio_summary(
            &sent_at.screen_audio,
            arrivals.screen_audio,
            SCREEN_AUDIO_PERIOD,
        );
        let video = self.video.await?;
        Ok(PeerReport {
            voice_sent: sent_at.voice.len(),
            voice_received: voice.received,
            voice_p50_ms: voice.p50_ms,
            voice_p95_ms: voice.p95_ms,
            voice_max_gap_ms: voice.max_gap_ms,
            voice_max_missing_ms: voice.max_missing_ms,
            screen_audio_sent: sent_at.screen_audio.len(),
            screen_audio_received: screen.received,
            screen_audio_p50_ms: screen.p50_ms,
            screen_audio_p95_ms: screen.p95_ms,
            screen_audio_max_gap_ms: screen.max_gap_ms,
            screen_audio_max_missing_ms: screen.max_missing_ms,
            video_packets_received: video.len(),
            video_max_gap_ms: max_gap_ms(video.into_iter()),
            quic_before_load,
            quic_after_drain,
        })
    }
}

async fn send_voice(viewers: &[Viewer], duration_seconds: u64) -> Result<Vec<Instant>> {
    let mut encoder = VoiceEncoder::new()?;
    let tone: Vec<_> = (0..FRAME_SAMPLES)
        .map(|sample| (12_000.0 * (sample as f64 * 0.23).sin()) as i16)
        .collect();
    let mut clock = interval(FRAME_DURATION);
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut sent_at = Vec::with_capacity(duration_seconds as usize * 50);
    for sequence in 0..duration_seconds * 50 {
        clock.tick().await;
        let packet = encoder.encode(
            VoiceHeader {
                session: 1,
                sequence,
            },
            &tone,
        )?;
        sent_at.push(Instant::now());
        for viewer in viewers {
            viewer
                .sending
                .send_datagram(route_voice(&packet, viewer.route))?;
        }
    }
    Ok(sent_at)
}

fn screen_audio_template() -> Vec<u8> {
    // CFA2 carries 5 ms of 48 kHz stereo S16LE. Five complete cycles keep
    // the synthetic 1 kHz test signal continuous across packet boundaries.
    let mut packet = Vec::with_capacity(20 + 240 * 4);
    packet.extend_from_slice(b"CFA2");
    packet.extend_from_slice(&SCREEN_AUDIO_SESSION.to_be_bytes());
    packet.extend_from_slice(&0u64.to_be_bytes());
    for frame in 0..240 {
        let phase = std::f64::consts::TAU * f64::from(frame) / 48.0;
        let sample = ((phase.sin() * 8192.0) as i16).to_le_bytes();
        packet.extend_from_slice(&sample);
        packet.extend_from_slice(&sample);
    }
    packet
}

async fn send_screen_audio(
    viewers: &[Viewer],
    config: FixtureConfig,
    scenario: Scenario,
) -> Result<Vec<Instant>> {
    if !config.screen_audio || matches!(scenario, Scenario::VoiceOnly) {
        return Ok(Vec::new());
    }
    let mut packet = screen_audio_template();
    ensure!(
        ScreenAudioInput::is_packet(&packet),
        "Invalid CFA2 fixture packet"
    );
    let count = config.duration_seconds * 1_000 / SCREEN_AUDIO_PERIOD.as_millis() as u64;
    let mut sent_at = Vec::with_capacity(count as usize);
    let mut clock = interval(SCREEN_AUDIO_PERIOD);
    // Catch up short scheduler delays so 200 packets per second keep sharing
    // the same uplink with voice and video throughout the measurement.
    clock.set_missed_tick_behavior(MissedTickBehavior::Burst);
    for sequence in 0..count {
        clock.tick().await;
        packet[12..20].copy_from_slice(&sequence.to_be_bytes());
        let bytes = Bytes::copy_from_slice(&packet);
        sent_at.push(Instant::now());
        for viewer in viewers {
            viewer.sending.send_datagram(bytes.clone())?;
        }
    }
    Ok(sent_at)
}

async fn send_video(
    config: FixtureConfig,
    scenario: Scenario,
    video: &broadcast::Sender<Bytes>,
    pressure: &VideoSendPressure,
) -> Result<u64> {
    if matches!(scenario, Scenario::VoiceOnly) {
        return Ok(0);
    }
    let mut clock = interval(Duration::from_nanos(1_000_000_000 / VIDEO_FPS));
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let fixed_bitrate = u64::from(config.maximum_video_mbps) * 1_000_000 / config.viewers as u64;
    let mut adaptive = AdaptiveBitrate::new(
        config.minimum_video_mbps,
        (!matches!(scenario, Scenario::AutomaticVideo)).then_some(config.maximum_video_mbps),
        Instant::now(),
        pressure.feedback(),
    );
    let mut bitrate = fixed_bitrate;
    for sequence in 0..config.duration_seconds * VIDEO_FPS {
        clock.tick().await;
        if matches!(scenario, Scenario::AdaptiveVideo | Scenario::AutomaticVideo) {
            bitrate = adaptive.update_target(Instant::now(), pressure.feedback(), bitrate);
        }
        let keyframe = sequence % (VIDEO_FPS / 2) == 0;
        let mut payload = vec![0x42; (bitrate / (8 * VIDEO_FPS)).max(4) as usize];
        payload[..4].copy_from_slice(&[0, 0, 1, if keyframe { 0x65 } else { 0x41 }]);
        let bytes = EncodedVideoPacket {
            codec: Default::default(),
            session: 1,
            sequence,
            timestamp: sequence * 1_000_000 / VIDEO_FPS,
            width: 3840,
            height: 2160,
            keyframe,
            payload: Bytes::from(payload),
        }
        .pack()?;
        video
            .send(bytes)
            .context("Fixture lost all video subscribers")?;
    }
    Ok(bitrate)
}

async fn run_scenario(config: FixtureConfig, scenario: Scenario) -> Result<ScenarioReport> {
    let node = bind_loopback(PROTOCOL, Some(config.link), config.system_socket_defaults).await?;
    let publisher = node.endpoint;
    let uplink = node.uplink.context("Missing simulated uplink")?;
    let pressure = Arc::new(VideoSendPressure::default());
    let (video, _) = broadcast::channel(16);
    let mut viewers = Vec::with_capacity(config.viewers);
    for index in 0..config.viewers {
        viewers.push(
            Viewer::connect(
                &publisher,
                viewer_route(index),
                &video,
                pressure.clone(),
                config.system_socket_defaults,
            )
            .await?,
        );
    }
    pressure.set_audience(viewers.len(), false);
    let before_load: Vec<_> = viewers.iter().map(Viewer::quic_report).collect();
    let (voice, final_video_bps_per_viewer, screen_audio) = tokio::try_join!(
        send_voice(&viewers, config.duration_seconds),
        send_video(config, scenario, &video, &pressure),
        send_screen_audio(&viewers, config, scenario),
    )?;
    sleep(Duration::from_millis(
        config.link.queue_ms + config.link.delay_ms + config.link.reorder_delay_ms + 550,
    ))
    .await;
    let link = uplink.metrics();
    ensure!(
        link.forwarded_datagrams > 0,
        "UDP shaper forwarded no datagrams"
    );
    ensure!(link.send_errors == 0, "Loopback UDP returned a send error");
    let feedback = pressure.feedback();
    let sent_at = Arc::new(AudioTimes {
        voice,
        screen_audio,
    });
    let mut finishing = JoinSet::new();
    for (index, (viewer, quic_before_load)) in viewers.into_iter().zip(before_load).enumerate() {
        let sent_at = sent_at.clone();
        finishing.spawn(async move {
            Ok::<_, anyhow::Error>((index, viewer.finish(&sent_at, quic_before_load).await?))
        });
    }
    let (_, peers) = tokio::join!(publisher.close(), async {
        let mut peers = Vec::with_capacity(config.viewers);
        while let Some(report) = finishing.join_next().await {
            peers.push(report??);
        }
        peers.sort_by_key(|(index, _)| *index);
        Ok::<_, anyhow::Error>(
            peers
                .into_iter()
                .map(|(_, report)| report)
                .collect::<Vec<_>>(),
        )
    });
    let peers = peers?;
    ensure!(
        peers.iter().all(|peer| peer.voice_received > 0),
        "A viewer received no voice samples"
    );
    Ok(ScenarioReport {
        scenario,
        link,
        socket_receive_bytes: node.receive_buffer_bytes,
        socket_send_bytes: node.send_buffer_bytes,
        delay_samples: feedback.delay_samples,
        loss_samples: feedback.loss_samples,
        blocked_video_writes: feedback.blocked_writes,
        final_video_bps_per_viewer,
        video_packets_sent_per_viewer: if matches!(scenario, Scenario::VoiceOnly) {
            0
        } else {
            config.duration_seconds * VIDEO_FPS
        },
        peers,
    })
}

pub async fn impaired_voice_video() -> Result<()> {
    let config = FixtureConfig::from_environment()?;
    let connection_budget = Duration::from_millis(
        config.link.delay_ms * CONNECT_AND_CLOSE_ROUND_TRIPS * config.viewers as u64,
    );
    let scenario_budget = Duration::from_secs(config.duration_seconds + 20) + connection_budget;
    let mut scenarios = Vec::new();
    for scenario in [
        Scenario::VoiceOnly,
        Scenario::FixedVideo,
        Scenario::AdaptiveVideo,
        Scenario::AutomaticVideo,
    ] {
        let report = timeout(scenario_budget, run_scenario(config, scenario))
            .await
            .with_context(|| format!("{scenario:?} exceeded the fixture deadline"))??;
        scenarios.push(report);
    }
    println!(
        "CAMPFIRE_IMPAIRMENT {}",
        serde_json::to_string(
            &serde_json::json!({"schema_version": 1, "config": config, "scenarios": scenarios})
        )?
    );
    Ok(())
}

pub fn screen_audio_is_opt_in_and_the_template_matches_the_receiver() {
    let defaults: FixtureConfig = serde_json::from_str("{}").unwrap();
    assert!(!defaults.screen_audio);
    let packet = screen_audio_template();
    assert!(ScreenAudioInput::is_packet(&packet));
    assert_eq!(packet.len(), 980);
    assert_eq!(&packet[4..12], &SCREEN_AUDIO_SESSION.to_be_bytes());

    let voice = VoiceEncoder::new()
        .unwrap()
        .encode(
            VoiceHeader {
                session: 1,
                sequence: 17,
            },
            &[0; FRAME_SAMPLES],
        )
        .unwrap();
    let route = viewer_route(0);
    let routed = route_voice(&voice, route);
    assert_eq!(routed.len(), voice.len() + ROUTED_VOICE_HEADER_BYTES);
    assert_eq!(received_voice(&routed, route).unwrap().sequence, 17);
    assert!(received_voice(&routed, viewer_route(1)).is_none());
    assert!(received_voice(&voice, route).is_none());
    assert!(received_voice(&packet, route).is_none());
}

pub fn gaps_use_arrival_order_and_missing_audio_includes_the_ends() {
    campfire_networking::udp_fixture::queue_drop_reasons_are_distinct();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let sent: Vec<_> = (0..7).map(|i| at(i * 5)).collect();
    let arrivals = vec![(3, at(20)), (3, at(21)), (1, at(25)), (4, at(60))];
    let audio = audio_summary(&sent, arrivals, SCREEN_AUDIO_PERIOD);
    assert_eq!(audio.received, 3);
    assert_eq!(audio.max_gap_ms, Some(35.0));
    assert_eq!(audio.max_missing_ms, Some(10));
    let lost = audio_summary(&sent, Vec::new(), FRAME_DURATION);
    assert_eq!(lost.max_gap_ms, None);
    assert_eq!(lost.max_missing_ms, Some(140));
    let disabled = audio_summary(&[], Vec::new(), SCREEN_AUDIO_PERIOD);
    assert_eq!(disabled.max_missing_ms, None);
}
