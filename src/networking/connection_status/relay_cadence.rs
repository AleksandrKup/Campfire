//! Same-PC relay control. This does not establish voice quality between two PCs.
use super::{ConnectionStatus, Route};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use iroh::{
    Endpoint, RelayMode, RelayUrl, TransportAddr,
    defaults::prod,
    endpoint::{Connection, default_relay_mode, presets},
};
use std::time::{Duration, Instant};

const PROTOCOL: &[u8] = b"campfire/relay-cadence/1";
const PACKETS: usize = 1000;

struct TransportSample {
    at: Instant,
    sent_frames: u64,
    received_frames: u64,
    send_buffer_space: usize,
    submitted_relay_bytes: u64,
    delivered_relay_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RelaySelection {
    Auto,
    Europe,
    NorthAmericaEast,
}

impl RelaySelection {
    fn from_environment() -> Result<Self> {
        match std::env::var("CAMPFIRE_TEST_RELAY_REGION") {
            Ok(value) => Self::parse(&value),
            Err(std::env::VarError::NotPresent) => Ok(Self::Auto),
            Err(error) => Err(error).context("Invalid CAMPFIRE_TEST_RELAY_REGION"),
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "auto" => Ok(Self::Auto),
            "eu" => Ok(Self::Europe),
            "na_east" => Ok(Self::NorthAmericaEast),
            _ => anyhow::bail!("CAMPFIRE_TEST_RELAY_REGION must be auto, eu or na_east"),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Europe => "eu",
            Self::NorthAmericaEast => "na_east",
        }
    }

    fn mode(self) -> RelayMode {
        match self {
            Self::Auto => default_relay_mode(),
            Self::Europe => RelayMode::Custom(prod::default_eu_relay().into()),
            Self::NorthAmericaEast => RelayMode::Custom(prod::default_na_east_relay().into()),
        }
    }

    fn check_paths(
        self,
        source: &Connection,
        destination: &Connection,
    ) -> Result<[&'static str; 2]> {
        let source_region = selected_relay_region(source);
        let destination_region = selected_relay_region(destination);
        let requested_region = self.label();
        ensure!(
            self == Self::Auto
                || (source_region == requested_region && destination_region == requested_region),
            "Expected relay {requested_region}, selected source={source_region} destination={destination_region}"
        );
        Ok([source_region, destination_region])
    }
}

fn relay_region(relay: &RelayUrl) -> &'static str {
    let host = relay.host_str().map(|host| host.trim_end_matches('.'));
    [
        (prod::EU_RELAY_HOSTNAME, "eu"),
        (prod::NA_EAST_RELAY_HOSTNAME, "na_east"),
        (prod::NA_WEST_RELAY_HOSTNAME, "na_west"),
        (prod::AP_RELAY_HOSTNAME, "asia_pacific"),
    ]
    .into_iter()
    .find_map(|(hostname, region)| (host == Some(hostname.trim_end_matches('.'))).then_some(region))
    .unwrap_or("none_or_other")
}

fn home_relay_region(endpoint: &Endpoint) -> &'static str {
    endpoint
        .addr()
        .relay_urls()
        .map(relay_region)
        .find(|region| *region != "none_or_other")
        .unwrap_or("none_or_other")
}

fn selected_relay_region(connection: &Connection) -> &'static str {
    connection
        .paths()
        .iter()
        .find(|path| path.is_selected())
        .map_or("none_or_other", |path| match path.remote_addr() {
            TransportAddr::Relay(relay) => relay_region(relay),
            _ => "none_or_other",
        })
}

#[test]
fn relay_selection_uses_only_the_requested_official_region() -> Result<()> {
    assert_eq!(RelaySelection::parse("auto")?, RelaySelection::Auto);
    for region in ["eu", "na_east"] {
        let selection = RelaySelection::parse(region)?;
        let relays: Vec<_> = selection.mode().relay_map().urls();
        assert_eq!(relays.len(), 1);
        assert_eq!(relay_region(&relays[0]), region);
    }
    assert!(RelaySelection::parse("").is_err());
    assert!(RelaySelection::parse("https://example.com").is_err());
    Ok(())
}

fn progress_gap(samples: &[TransportSample], counter: impl Fn(&TransportSample) -> u64) -> f64 {
    // Cumulative relay counters already include the handshake. A baseline is
    // not progress during this flow, nor the beginning of a delivery pause.
    let mut previous_count = samples.first().map_or(0, &counter);
    let mut previous_progress = None;
    let mut maximum = Duration::ZERO;
    for sample in samples {
        let count = counter(sample);
        if count > previous_count {
            if let Some(previous) = previous_progress {
                maximum = maximum.max(sample.at - previous);
            }
            previous_progress = Some(sample.at);
            previous_count = count;
        }
    }
    milliseconds(maximum)
}

#[test]
fn progress_intervals_exclude_a_preexisting_counter_baseline_and_idle_tail() {
    let start = Instant::now();
    let sample = |offset_ms, sent_frames| TransportSample {
        at: start + Duration::from_millis(offset_ms),
        sent_frames,
        received_frames: 0,
        send_buffer_space: 0,
        submitted_relay_bytes: 0,
        delivered_relay_bytes: 0,
    };
    let samples = [
        sample(0, 100),
        sample(200, 100),
        sample(220, 101),
        sample(240, 102),
        sample(2000, 102),
    ];
    assert_eq!(progress_gap(&samples, |sample| sample.sent_frames), 20.0);
    assert_eq!(
        progress_gap(&samples[..1], |sample| sample.sent_frames),
        0.0
    );
    assert_eq!(progress_gap(&[], |sample| sample.sent_frames), 0.0);
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn percentile(values: &mut [Duration], percentile: usize) -> f64 {
    values.sort_unstable();
    values
        .get(values.len().saturating_sub(1) * percentile / 100)
        .copied()
        .map(milliseconds)
        .unwrap_or(0.0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Uses public relays; reports cadence without a latency pass threshold"]
async fn paced_relay_datagrams_report_same_pc_delivery_gaps() -> Result<()> {
    measure_cadence(Route::Relay, RelaySelection::from_environment()?).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "20-second direct loopback control for the external relay cadence probe"]
async fn paced_direct_datagrams_report_same_pc_delivery_gaps() -> Result<()> {
    measure_cadence(Route::Direct, RelaySelection::Auto).await
}

fn builder(route: Route, relay_selection: RelaySelection) -> Result<iroh::endpoint::Builder> {
    match route {
        Route::Relay => Ok(Endpoint::builder(presets::N0)
            .clear_ip_transports()
            .relay_mode(relay_selection.mode())),
        Route::Direct => crate::networking::room::loopback_endpoint_builder(),
        Route::Unknown => anyhow::bail!("A control route must be explicit"),
    }
}

async fn measure_cadence(route: Route, relay_selection: RelaySelection) -> Result<()> {
    let host = builder(route, relay_selection)?
        .alpns(vec![PROTOCOL.to_vec()])
        .bind()
        .await?;
    let guest = match builder(route, relay_selection)?.bind().await {
        Ok(guest) => guest,
        Err(error) => {
            host.close().await;
            return Err(error.into());
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(75), async {
        if route == Route::Relay {
            tokio::join!(host.online(), guest.online());
        }
        let accepting = async {
            host.accept()
                .await
                .context("Relay control host closed")?
                .await
                .map_err(anyhow::Error::from)
        };
        let (accepted, connected) = tokio::join!(accepting, guest.connect(host.addr(), PROTOCOL));
        let accepted = accepted?;
        let connected = connected?;
        for connection in [&accepted, &connected] {
            ensure!(
                ConnectionStatus::sample(connection).route == route,
                "Unexpected control route"
            );
        }
        let [source_relay_start, destination_relay_start] = relay_selection
            .check_paths(&connected, &accepted)
            .context("Relay path before the control run")?;
        let sending = async {
            let mut sent = Vec::with_capacity(PACKETS);
            let mut timer = tokio::time::interval(Duration::from_millis(20));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            for sequence in 0..PACKETS {
                timer.tick().await;
                let mut packet = vec![0_u8; 96];
                packet[..8].copy_from_slice(&(sequence as u64).to_be_bytes());
                let submitted = Instant::now();
                connected.send_datagram(Bytes::from(packet))?;
                sent.push(submitted);
            }
            Ok::<_, anyhow::Error>(sent)
        };
        let receiving = async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
            let mut received = Vec::with_capacity(PACKETS);
            let mut seen = vec![false; PACKETS];
            loop {
                let packet = match tokio::time::timeout_at(deadline, accepted.read_datagram()).await {
                    Ok(result) => result?,
                    Err(_) => break,
                };
                let arrival = Instant::now();
                ensure!(packet.len() == 96, "Unexpected control packet length");
                let sequence = u64::from_be_bytes(packet[..8].try_into()?);
                ensure!(sequence < PACKETS as u64, "Unexpected control sequence");
                let sequence = sequence as usize;
                ensure!(!seen[sequence], "Duplicate control sequence");
                seen[sequence] = true;
                received.push((sequence, arrival));
                if received.len() == PACKETS {
                    break;
                }
            }
            Ok::<_, anyhow::Error>(received)
        };
        let sampling = async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(23);
            let mut timer = tokio::time::interval(Duration::from_millis(20));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut samples = Vec::with_capacity(1200);
            let mut dropped_samples = 0;
            while tokio::time::timeout_at(deadline, timer.tick()).await.is_ok() {
                let sample = TransportSample {
                    at: Instant::now(),
                    sent_frames: connected.stats().frame_tx.datagram,
                    received_frames: accepted.stats().frame_rx.datagram,
                    send_buffer_space: connected.datagram_send_buffer_space(),
                    submitted_relay_bytes: guest.metrics().socket.send_relay.get(),
                    delivered_relay_bytes: host.metrics().socket.recv_data_relay.get(),
                };
                if samples.len() < 1200 {
                    samples.push(sample);
                } else {
                    dropped_samples += 1;
                }
            }
            (samples, dropped_samples)
        };
        let (sent, received, (samples, dropped_samples)) = tokio::join!(sending, receiving, sampling);
        let sent = sent?;
        let received = received?;
        ensure!(!received.is_empty(), "No relay control packets arrived");
        let mut send_intervals: Vec<_> = sent.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let mut consecutive_gaps: Vec<_> = received
            .windows(2)
            .filter(|pair| pair[1].0 == pair[0].0 + 1)
            .map(|pair| pair[1].1 - pair[0].1)
            .collect();
        let pauses = consecutive_gaps
            .iter()
            .filter(|gap| **gap > Duration::from_millis(160))
            .count();
        let mut delivery_delays: Vec<_> = received
            .iter()
            .map(|(sequence, arrival)| arrival.saturating_duration_since(sent[*sequence]))
            .collect();
        let source = ConnectionStatus::sample(&connected);
        let destination = ConnectionStatus::sample(&accepted);
        ensure!(
            source.route == route && destination.route == route,
            "Control changed route"
        );
        let [source_relay_end, destination_relay_end] = relay_selection
            .check_paths(&connected, &accepted)
            .context("Relay path after the control run")?;
        println!(
            "SAME_PC_CADENCE_CONTROL route={route:?} sent={} received={} consecutive_pairs={} send_p95_ms={:.3} send_max_ms={:.3} consecutive_gap_p95_ms={:.3} consecutive_gap_max_ms={:.3} gaps_over_160ms={} submit_to_receive_p95_ms={:.3} submit_to_receive_max_ms={:.3} source_rtt_ms={:?} destination_rtt_ms={:?}; not a two-PC voice PASS",
            sent.len(),
            received.len(),
            consecutive_gaps.len(),
            percentile(&mut send_intervals, 95),
            percentile(&mut send_intervals, 100),
            percentile(&mut consecutive_gaps, 95),
            percentile(&mut consecutive_gaps, 100),
            pauses,
            percentile(&mut delivery_delays, 95),
            percentile(&mut delivery_delays, 100),
            source.round_trip.map(milliseconds),
            destination.round_trip.map(milliseconds),
        );
        let sample_gap = samples
            .windows(2)
            .map(|pair| pair[1].at - pair[0].at)
            .max()
            .map(milliseconds)
            .unwrap_or(0.0);
        println!(
            "SAME_PC_QUIC_SAMPLES route={route:?} samples={} dropped_samples={} sampler_max_gap_ms={sample_gap:.3} tx_progress_max_gap_ms={:.3} rx_progress_max_gap_ms={:.3} min_send_buffer_space={} sampled_tx_frames={} sampled_rx_frames={} final_tx_frames={} final_rx_frames={}; counters are QUIC processing, not socket delivery; timer delay must be considered",
            samples.len(),
            dropped_samples,
            progress_gap(&samples, |sample| sample.sent_frames),
            progress_gap(&samples, |sample| sample.received_frames),
            samples.iter().map(|sample| sample.send_buffer_space).min().unwrap_or(0),
            samples.last().map_or(0, |sample| sample.sent_frames),
            samples.last().map_or(0, |sample| sample.received_frames),
            connected.stats().frame_tx.datagram,
            accepted.stats().frame_rx.datagram,
        );
        let first_sample = samples
            .partition_point(|sample| sample.at < sent[0])
            .saturating_sub(1);
        let last_arrival = received.last().expect("Nonempty control arrivals").1;
        let after_last_sample = (samples.partition_point(|sample| sample.at <= last_arrival) + 1)
            .min(samples.len());
        let flow_samples = &samples[first_sample..after_last_sample];
        println!(
            "SAME_PC_RELAY_BOUNDARIES route={route:?} source_home_region={} destination_home_region={} flow_samples={} relay_sink_progress_max_gap_ms={:.3} relay_receive_progress_max_gap_ms={:.3} flow_relay_sink_bytes={} flow_relay_receive_bytes={}; byte counters include ACK/control traffic; sink acceptance is not wire delivery; window excludes post-flow idle",
            home_relay_region(&guest),
            home_relay_region(&host),
            flow_samples.len(),
            progress_gap(flow_samples, |sample| sample.submitted_relay_bytes),
            progress_gap(flow_samples, |sample| sample.delivered_relay_bytes),
            flow_samples.last().map_or(0, |sample| sample.submitted_relay_bytes)
                .saturating_sub(flow_samples.first().map_or(0, |sample| sample.submitted_relay_bytes)),
            flow_samples.last().map_or(0, |sample| sample.delivered_relay_bytes)
                .saturating_sub(flow_samples.first().map_or(0, |sample| sample.delivered_relay_bytes)),
        );
        println!(
            "SAME_PC_RELAY_PATH route={route:?} requested_region={} source_selected_start={source_relay_start} destination_selected_start={destination_relay_start} source_selected_end={source_relay_end} destination_selected_end={destination_relay_end}",
            relay_selection.label(),
        );
        Ok::<_, anyhow::Error>(())
    })
    .await;
    tokio::join!(host.close(), guest.close());
    result.context("Same-PC relay control timed out")?
}
