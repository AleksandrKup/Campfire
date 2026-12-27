use super::AdaptiveBitrate;
use crate::media::video::EncodedVideoPacket;
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use campfire_audio::voice_codec::{FRAME_DURATION, FRAME_SAMPLES, VoiceEncoder, VoiceHeader};
use campfire_networking::udp_fixture::{LinkMetrics, LinkProfile, bind_loopback};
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
const CONNECT_AND_CLOSE_ROUND_TRIPS: u64 = 8;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct FixtureConfig {
    viewers: usize,
    duration_seconds: u64,
    maximum_video_mbps: u32,
    minimum_video_mbps: u32,
    link: LinkProfile,
}

impl Default for FixtureConfig {
    fn default() -> Self {
        Self {
            viewers: 2,
            duration_seconds: 10,
            maximum_video_mbps: 5,
            minimum_video_mbps: 0,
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
    video_packets_received: usize,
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
    delay_samples: u64,
    loss_samples: u64,
    blocked_video_writes: u64,
    final_video_bps_per_viewer: u64,
    video_packets_sent_per_viewer: u64,
    peers: Vec<PeerReport>,
}

type VoiceArrivals = Vec<(usize, Instant)>;

struct Viewer {
    endpoint: Endpoint,
    sending: Connection,
    receiving: Connection,
    voice: JoinHandle<VoiceArrivals>,
    video: JoinHandle<usize>,
}

impl Viewer {
    async fn connect(
        sender: &Endpoint,
        video: &broadcast::Sender<Bytes>,
        pressure: Arc<VideoSendPressure>,
    ) -> Result<Self> {
        let node = bind_loopback(PROTOCOL, None).await?;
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
            move |peer, packet| {
                let _ = video_events.try_send((peer.to_owned(), packet));
                false
            },
        );
        let video = tokio::task::spawn_blocking(move || packets.iter().count());
        let voice = {
            let receiving = receiving.clone();
            tokio::spawn(async move {
                let mut arrivals = Vec::new();
                while let Ok(packet) = receiving.read_datagram().await {
                    let arrival = Instant::now();
                    if let Some(header) = VoiceHeader::parse(&packet) {
                        arrivals.push((header.sequence as usize, arrival));
                    }
                }
                arrivals
            })
        };
        Ok(Self {
            endpoint,
            sending,
            receiving,
            voice,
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

    async fn finish(self, sent_at: &[Instant], quic_before_load: QuicReport) -> Result<PeerReport> {
        let quic_after_drain = self.quic_report();
        self.receiving.close(0u32.into(), b"fixture complete");
        self.endpoint.close().await;
        let mut seen = vec![false; sent_at.len()];
        let mut delays: Vec<_> = self
            .voice
            .await?
            .into_iter()
            .filter_map(|(sequence, arrival)| {
                let start = sent_at.get(sequence)?;
                if std::mem::replace(&mut seen[sequence], true) {
                    return None;
                }
                Some(arrival.saturating_duration_since(*start).as_secs_f64() * 1000.0)
            })
            .collect();
        delays.sort_by(f64::total_cmp);
        let percentile = |quantile: f64| {
            let index = (delays.len().saturating_sub(1) as f64 * quantile).ceil() as usize;
            delays.get(index).copied()
        };
        Ok(PeerReport {
            voice_sent: sent_at.len(),
            voice_received: delays.len(),
            voice_p50_ms: percentile(0.5),
            voice_p95_ms: percentile(0.95),
            video_packets_received: self.video.await?,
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
            viewer.sending.send_datagram(packet.clone())?;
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
    let node = bind_loopback(PROTOCOL, Some(config.link)).await?;
    let publisher = node.endpoint;
    let uplink = node.uplink.context("Missing simulated uplink")?;
    let pressure = Arc::new(VideoSendPressure::default());
    let (video, _) = broadcast::channel(16);
    let mut viewers = Vec::with_capacity(config.viewers);
    for _ in 0..config.viewers {
        viewers.push(Viewer::connect(&publisher, &video, pressure.clone()).await?);
    }
    pressure.set_audience(viewers.len(), false);
    let before_load: Vec<_> = viewers.iter().map(Viewer::quic_report).collect();
    let (sent_at, final_video_bps_per_viewer) = tokio::try_join!(
        send_voice(&viewers, config.duration_seconds),
        send_video(config, scenario, &video, &pressure),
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
    let sent_at = Arc::new(sent_at);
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
