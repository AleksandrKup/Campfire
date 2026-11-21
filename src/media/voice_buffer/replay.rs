use super::{PACKET_DURATION, VoiceBuffer};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use std::{
    fs::File,
    io::Read,
    time::{Duration, Instant},
};

const CALLBACK_PERIOD: Duration = Duration::from_millis(10);
const PHASES_MS: [u64; 5] = [0, 2, 4, 6, 8];
const MAX_TRACE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ARRIVALS: usize = 20_000;
const MAX_SPAN: Duration = Duration::from_secs(600);

#[derive(Clone, Copy)]
struct Arrival {
    at: Duration,
    sequence: u64,
}

#[derive(Clone, Copy)]
enum StartPolicy {
    TimerOnly,
    ReadyPreroll,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Replay {
    played: usize,
    concealed: usize,
    first_played: Option<Duration>,
    largest_played_gap: Duration,
}

fn replay(arrivals: &[Arrival], phase: Duration, policy: StartPolicy) -> Replay {
    let epoch = Instant::now();
    let end = arrivals.last().expect("a replay needs arrivals").at + Duration::from_millis(400);
    let mut arrivals = arrivals.iter().peekable();
    let mut buffer = VoiceBuffer::default();
    let mut result = Replay::default();
    let mut callback = phase;
    let mut next_frame = phase;
    let mut previous_played = None;
    while callback <= end {
        while let Some(arrival) = arrivals.next_if(|arrival| arrival.at <= callback) {
            buffer.insert(
                arrival.sequence,
                Bytes::from_static(&[0]),
                epoch + arrival.at,
            );
        }
        if callback >= next_frame {
            if let StartPolicy::TimerOnly = policy {
                buffer.contiguous_preroll_ready = false;
            }
            if let Some(frame) = buffer.pop_packet(epoch + callback) {
                next_frame = callback + PACKET_DURATION;
                if frame.payload.is_some() {
                    result.played += 1;
                    result.first_played.get_or_insert(callback);
                    if let Some(previous) = previous_played {
                        result.largest_played_gap =
                            result.largest_played_gap.max(callback - previous);
                    }
                    previous_played = Some(callback);
                } else {
                    result.concealed += 1;
                }
            }
        }
        callback += CALLBACK_PERIOD;
    }
    result
}

fn compare(arrivals: &[Arrival], phase_ms: u64) -> [Replay; 2] {
    let phase = Duration::from_millis(phase_ms);
    [
        replay(arrivals, phase, StartPolicy::TimerOnly),
        replay(arrivals, phase, StartPolicy::ReadyPreroll),
    ]
}

#[test]
fn same_arrivals_preserve_steady_playback_and_resume_a_contiguous_burst_sooner() {
    let steady: Vec<_> = (0..40)
        .map(|sequence| Arrival {
            at: PACKET_DURATION * sequence as u32,
            sequence,
        })
        .collect();
    let burst: Vec<_> = steady[..6]
        .iter()
        .copied()
        .chain((6..14).map(|sequence| Arrival {
            at: Duration::from_secs(1),
            sequence,
        }))
        .collect();
    for phase in PHASES_MS {
        let [old, ready] = compare(&steady, phase);
        assert_eq!(old, ready, "steady stream, phase {phase}");
        assert_eq!(ready.played, steady.len());

        let [old, ready] = compare(&burst, phase);
        assert_eq!(old.first_played, ready.first_played);
        assert!(
            ready.largest_played_gap < old.largest_played_gap,
            "burst, phase {phase}"
        );
    }
}

#[test]
fn same_arrivals_resume_after_the_missing_prefix_frame_arrives() {
    let reordered: Vec<_> = [0, 2, 3, 4, 5, 1]
        .into_iter()
        .map(|sequence| Arrival {
            at: if sequence == 1 {
                PACKET_DURATION
            } else {
                Duration::ZERO
            },
            sequence,
        })
        .collect();
    for phase in PHASES_MS {
        let [old, ready] = compare(&reordered, phase);
        let started = ready.first_played.expect("ready policy played a frame");
        assert!(started >= PACKET_DURATION, "gap, phase {phase}");
        assert!(started < old.first_played.expect("timer policy played a frame"));
    }
}

fn parse_network_arrivals(csv: &str) -> Result<(u64, Vec<Arrival>)> {
    let mut lines = csv.lines();
    let metadata = lines.next().context("Missing voice trace metadata")?;
    let dropped = metadata
        .strip_prefix("# dropped_trace_events=")
        .context("Invalid voice trace metadata")?
        .parse()?;
    let header = lines.next().context("Missing voice trace columns")?;
    ensure!(
        matches!(
            header,
            "elapsed_us,stream,sequence,stage" | "elapsed_us,stream,sequence,stage,route"
        ),
        "Invalid voice trace columns"
    );
    let mut arrivals = Vec::new();
    let mut source_stream = None;
    for line in lines {
        let mut fields = line.split(',');
        let elapsed = fields.next().context("Missing elapsed time")?;
        let stream = fields.next().context("Missing stream")?;
        let sequence = fields.next().context("Missing sequence")?;
        if fields.next() != Some("network") {
            continue;
        }
        ensure!(arrivals.len() < MAX_ARRIVALS, "Too many network arrivals");
        let stream = stream.parse::<u64>()?;
        ensure!(
            *source_stream.get_or_insert(stream) == stream,
            "Expected one incoming voice stream"
        );
        arrivals.push(Arrival {
            at: Duration::from_micros(elapsed.parse()?),
            sequence: sequence.parse()?,
        });
    }
    ensure!(!arrivals.is_empty(), "No network arrivals");
    arrivals.sort_by_key(|arrival| arrival.at);
    let origin = arrivals[0].at;
    for arrival in &mut arrivals {
        arrival.at -= origin;
    }
    ensure!(
        arrivals.last().unwrap().at <= MAX_SPAN,
        "Voice trace is too long"
    );
    Ok((dropped, arrivals))
}

#[test]
#[ignore = "Uses one local test-profile voice arrival CSV; opens no devices"]
fn compare_local_voice_preroll_replay() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let diagnostics = crate::storage::DataPaths::initialize()?
        .settings
        .join("Diagnostics")
        .canonicalize()?;
    let source = diagnostics
        .join("voice-packet-timing-replay.csv")
        .canonicalize()?;
    ensure!(
        source.parent() == Some(diagnostics.as_path()),
        "Replay fixture must stay in Diagnostics"
    );
    let mut csv = String::new();
    File::open(source)?
        .take(MAX_TRACE_BYTES + 1)
        .read_to_string(&mut csv)?;
    ensure!(
        csv.len() as u64 <= MAX_TRACE_BYTES,
        "Voice trace is too large"
    );
    let (trace_drops, arrivals) = parse_network_arrivals(&csv)?;
    println!(
        "VOICE_PREROLL_REPLAY arrivals={} trace_drops={trace_drops} callback_ms={}",
        arrivals.len(),
        CALLBACK_PERIOD.as_millis()
    );
    for phase in PHASES_MS {
        let [old, ready] = compare(&arrivals, phase);
        println!(
            "VOICE_PREROLL_PHASE phase_ms={phase} timer_played={} ready_played={} timer_concealed={} ready_concealed={} timer_first_ms={:?} ready_first_ms={:?} timer_max_gap_ms={} ready_max_gap_ms={}",
            old.played,
            ready.played,
            old.concealed,
            ready.concealed,
            old.first_played.map(|at| at.as_millis()),
            ready.first_played.map(|at| at.as_millis()),
            old.largest_played_gap.as_millis(),
            ready.largest_played_gap.as_millis(),
        );
    }
    Ok(())
}
