//! Direct QUIC datagram cadence on loopback.
use super::{ConnectionStatus, Route};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use std::time::{Duration, Instant};

const PROTOCOL: &[u8] = b"campfire/direct-cadence/1";
const PACKETS: usize = 1000;

struct TransportSample {
    at: Instant,
    sent_frames: u64,
    received_frames: u64,
    send_buffer_space: usize,
}

fn progress_gap(samples: &[TransportSample], counter: impl Fn(&TransportSample) -> u64) -> f64 {
    // Cumulative transport counters already include the handshake. A baseline is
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
#[ignore = "20-second direct loopback datagram cadence check"]
async fn paced_direct_datagrams_report_same_pc_delivery_gaps() -> Result<()> {
    measure_cadence().await
}

async fn measure_cadence() -> Result<()> {
    let host = crate::networking::room::loopback_endpoint_builder()?
        .alpns(vec![PROTOCOL.to_vec()])
        .bind()
        .await?;
    let guest = match crate::networking::room::loopback_endpoint_builder()?
        .bind()
        .await
    {
        Ok(guest) => guest,
        Err(error) => {
            host.close().await;
            return Err(error.into());
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(75), async {
        let accepting = async {
            host.accept()
                .await
                .context("Direct control host closed")?
                .await
                .map_err(anyhow::Error::from)
        };
        let (accepted, connected) = tokio::join!(accepting, guest.connect(host.addr(), PROTOCOL));
        let accepted = accepted?;
        let connected = connected?;
        for connection in [&accepted, &connected] {
            ensure!(
                ConnectionStatus::sample(connection).route == Route::Direct,
                "Unexpected control route"
            );
        }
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
        ensure!(!received.is_empty(), "No direct control packets arrived");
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
            source.route == Route::Direct && destination.route == Route::Direct,
            "Control changed route"
        );
        println!(
            "SAME_PC_CADENCE_CONTROL route=direct sent={} received={} consecutive_pairs={} send_p95_ms={:.3} send_max_ms={:.3} consecutive_gap_p95_ms={:.3} consecutive_gap_max_ms={:.3} gaps_over_160ms={} submit_to_receive_p95_ms={:.3} submit_to_receive_max_ms={:.3} source_rtt_ms={:?} destination_rtt_ms={:?}; not a two-PC voice PASS",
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
            "SAME_PC_QUIC_SAMPLES route=direct samples={} dropped_samples={} sampler_max_gap_ms={sample_gap:.3} tx_progress_max_gap_ms={:.3} rx_progress_max_gap_ms={:.3} min_send_buffer_space={} sampled_tx_frames={} sampled_rx_frames={} final_tx_frames={} final_rx_frames={}; counters are QUIC processing, not socket delivery; timer delay must be considered",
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
        Ok::<_, anyhow::Error>(())
    })
    .await;
    tokio::join!(host.close(), guest.close());
    result.context("Same-PC direct control timed out")?
}
