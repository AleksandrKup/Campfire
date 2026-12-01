//! Explicitly opted-in voice transport + process-only playback loopback checks.
use anyhow::{Context, Result, ensure};
use campfire_application::voice::AudioOutput;
use campfire_audio::Audio;
use campfire_networking::{mode::EndpointMode, room};
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

mod host;
mod link;
mod metrics;

struct OutputCapture {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<Vec<f32>>>>,
}
impl OutputCapture {
    fn start() -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || capture_output(flag, tx));
        let mut capture = Self {
            stop,
            thread: Some(thread),
        };
        if let Err(error) = rx.recv_timeout(Duration::from_secs(10))? {
            capture.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = capture.thread.take() {
                let _ = thread.join();
            }
            anyhow::bail!(error);
        }
        Ok(capture)
    }
    fn finish(mut self) -> Result<Vec<f32>> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread
            .take()
            .unwrap()
            .join()
            .map_err(|_| anyhow::anyhow!("Loopback thread panicked"))?
    }
}
impl Drop for OutputCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
fn capture_output(
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(), String>>,
) -> Result<Vec<f32>> {
    let result = (|| -> Result<Vec<f32>> {
        wasapi::initialize_mta().ok()?;
        struct Com;
        impl Drop for Com {
            fn drop(&mut self) {
                wasapi::deinitialize();
            }
        }
        let _com = Com;
        // Include ONLY this test process, never desktop, microphone or other apps.
        let mut client =
            wasapi::AudioClient::new_application_loopback_client(std::process::id(), true)?;
        let format = wasapi::WaveFormat::new(32, 32, wasapi::SampleType::Float, 48_000, 2, None);
        client.initialize_client(
            &format,
            wasapi::Direction::Capture,
            wasapi::StreamMode::EventsShared {
                autoconvert: true,
                buffer_duration_hns: 0,
            },
            None,
        )?;
        let event = client.set_get_eventhandle()?;
        let capture = client.get_audiocaptureclient()?;
        client.start_stream()?;
        let _ = ready.send(Ok(()));
        let mut bytes = VecDeque::new();
        let mut samples = VecDeque::new();
        let result = (|| -> Result<()> {
            while !stop.load(Ordering::Relaxed) {
                while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
                    capture.read_from_device_to_deque(&mut bytes)?;
                }
                while bytes.len() >= 8 {
                    let mut frame = [0; 8];
                    for byte in &mut frame {
                        *byte = bytes.pop_front().unwrap();
                    }
                    let left = f32::from_le_bytes(frame[..4].try_into()?);
                    let right = f32::from_le_bytes(frame[4..].try_into()?);
                    samples.push_back((left + right) * 0.5);
                    if samples.len() > 48_000 * 6 {
                        samples.pop_front();
                    }
                }
                let _ = event.wait_for_event(10);
            }
            Ok(())
        })();
        let _ = client.stop_stream();
        result?;
        Ok(samples.into_iter().collect())
    })();
    if let Err(error) = &result {
        let _ = ready.send(Err(error.to_string()));
    }
    result
}

fn tone_score(samples: &[f32]) -> (f64, f64) {
    samples
        .as_chunks::<4800>()
        .0
        .iter()
        .map(|window| {
            let (mut real, mut imaginary, mut energy) = (0.0, 0.0, 0.0);
            for (i, sample) in window.iter().enumerate() {
                let phase = std::f64::consts::TAU * 997.0 * i as f64 / 48_000.0;
                let x = *sample as f64;
                real += x * phase.cos();
                imaginary += x * phase.sin();
                energy += x * x;
            }
            (
                (real * real + imaginary * imaginary) / (energy * window.len() as f64).max(1e-12),
                (energy / window.len() as f64).sqrt(),
            )
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or_default()
}

#[test]
fn detector_rejects_silence_and_wrong_frequency() {
    let signal = |frequency: f32| {
        (0..9600)
            .map(|i| (std::f32::consts::TAU * frequency * i as f32 / 48_000.0).sin() * 0.05)
            .collect::<Vec<_>>()
    };
    assert!(tone_score(&signal(997.0)).0 > 0.45);
    assert!(tone_score(&signal(650.0)).0 < 0.01);
    assert_eq!(tone_score(&[0.0; 9600]), (0.0, 0.0));
}

#[test]
#[ignore = "Opt-in two-PC test; emits a quiet 997Hz tone, no microphone"]
fn peer_voice_probe() {
    run_peer().unwrap();
}

fn peer_profile(run: &str, role: &str) -> String {
    format!("voice-{run}-{role}")
}

fn probe_run_id() -> Result<String> {
    let run = std::env::var("CAMPFIRE_PROBE_RUN")?;
    ensure!(
        !run.is_empty()
            && run.len() <= 16
            && run
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
        "Invalid run ID"
    );
    Ok(run)
}

fn probe_network_mode() -> Result<EndpointMode> {
    match std::env::var("CAMPFIRE_PROBE_NETWORK_MODE").as_deref() {
        Ok("local_network") | Err(std::env::VarError::NotPresent) => Ok(EndpointMode::LocalNetwork),
        Ok("loopback") => Ok(EndpointMode::Loopback),
        _ => anyhow::bail!("Invalid voice probe network mode"),
    }
}

fn probe_network_name(mode: EndpointMode) -> &'static str {
    match mode {
        EndpointMode::LocalNetwork => "local_network",
        EndpointMode::Loopback => "loopback",
    }
}

fn probe_build() -> Result<(String, bool)> {
    let manifest: serde_json::Value = serde_json::from_str(crate::build_info::MANIFEST)?;
    let revision = manifest["git_revision"]
        .as_str()
        .unwrap_or("unavailable")
        .to_owned();
    let clean_build = manifest["modified_checkout"].as_bool() == Some(false);
    Ok((revision, clean_build))
}

fn require_probe_profile(profile: &str) -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    ensure!(
        std::env::var("CAMPFIRE_TEST_PROFILE").as_deref() == Ok(profile),
        "Voice probe requires the isolated profile for its run and role"
    );
    Ok(())
}

fn run_peer() -> Result<()> {
    let role = std::env::var("CAMPFIRE_PROBE_ROLE")?;
    ensure!(role == "initiator" || role == "responder", "Invalid role");
    let run = probe_run_id()?;
    let (revision, clean_build) = probe_build()?;
    if let Ok(expected) = std::env::var("CAMPFIRE_PROBE_REVISION") {
        ensure!(
            clean_build && revision == expected,
            "Voice probe binary was not built from the requested clean revision"
        );
    }
    require_probe_profile(&peer_profile(&run, &role))?;
    let mode = probe_network_mode()?;
    let settings = std::env::var("CAMPFIRE_PROBE_SETTINGS")?;
    let data: serde_json::Value = serde_json::from_slice(&std::fs::read(settings)?)?;
    let invite = room::Invite::parse(
        data["last_invite"]
            .as_str()
            .context("Missing last_invite")?,
    )?;
    let data_paths = crate::storage::initialize()?;
    let recording = crate::voice_timing_fixture::start(&data_paths, Instant::now())?;
    let diagnostics = data_paths.settings.join("Diagnostics");
    std::fs::create_dir_all(&diagnostics)?;
    let result_path = diagnostics.join("voice-probe-result.json");
    match std::fs::remove_file(&result_path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let output = Audio::open(data["output_device"].as_str().unwrap_or(""))?;
    let loopback = OutputCapture::start()?;
    let name = format!("CF probe {run} {role}");
    let peer_name = format!(
        "CF probe {run} {}",
        if role == "initiator" {
            "responder"
        } else {
            "initiator"
        }
    );
    let handle = room::start(data_paths.settings, name, Some(invite), mode);
    handle
        .audio
        .select_channel(Some(crate::voice_channels::VoiceChannel::General));
    let deadline = Instant::now() + Duration::from_secs(if mode.is_loopback() { 30 } else { 3600 });
    let waiting = format!("Voice probe {role}: waiting for the other test peer ({run})\n");
    eprint!("{waiting}");
    let peer = loop {
        ensure!(Instant::now() < deadline, "Other test peer did not connect");
        match handle.events.recv_timeout(Duration::from_millis(100)) {
            Ok(room::Event::Members(members)) => {
                if let Some(peer) = members.iter().find(|member| {
                    member.name == peer_name
                        && member.presence.voice_route().channel()
                            == Some(crate::voice_channels::VoiceChannel::General)
                }) {
                    break peer.address.id.to_string();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                anyhow::bail!("Voice probe network stopped")
            }
            _ => {}
        }
    };
    let peer_connected_at = Instant::now();
    let packets = campfire_audio::test_support::probe_tone_packets();
    let mut session = if role == "initiator" {
        Some(
            packets
                .first()
                .and_then(|packet| campfire_audio::voice_codec::VoiceHeader::parse(packet))
                .context("The initiator generated no voice packets")?
                .session,
        )
    } else {
        None
    };
    let readiness = session
        .map(|session| link::wait_for_voice_echo(&handle, &peer, session))
        .transpose()?;
    let submitted: Arc<Vec<OnceLock<Instant>>> =
        Arc::new((0..packets.len()).map(|_| OnceLock::new()).collect());
    let started = Instant::now();
    let send_thread = if role == "initiator" {
        let sender = handle.audio.clone();
        let packets = packets.clone();
        let submitted = submitted.clone();
        Some(std::thread::spawn(move || {
            let mut maximum_queue_wait = Duration::ZERO;
            for (sequence, packet) in packets.into_iter().enumerate() {
                std::thread::sleep(
                    (started + campfire_audio::voice_codec::FRAME_DURATION * sequence as u32)
                        .saturating_duration_since(Instant::now()),
                );
                let queued_at = Instant::now();
                let _ = submitted[sequence].set(queued_at);
                let sent = sender.blocking_send(packet);
                maximum_queue_wait = maximum_queue_wait.max(queued_at.elapsed());
                if sent.is_err() {
                    break;
                }
            }
            maximum_queue_wait
        }))
    } else {
        None
    };
    let mut received = HashSet::new();
    let mut roundtrip_ms = Vec::new();
    let mut arrivals = metrics::PacketArrivals::default();
    let mut maximum_echo_queue_wait = Duration::ZERO;
    let mut echo_processing_ms = Vec::new();
    let mut measuring = role == "initiator";
    let measurement_window = Duration::from_secs(10);
    let mut deadline = started
        + if measuring {
            measurement_window
        } else {
            link::READINESS_WINDOW
        };
    while Instant::now() < deadline && received.len() < packets.len() {
        if let Ok((from, bytes)) = handle.audio_events.recv_timeout(Duration::from_millis(100)) {
            let received_at = Instant::now();
            if from != peer {
                continue;
            }
            let header = campfire_audio::voice_codec::VoiceHeader::parse(&bytes)
                .context("Expected an Opus frame")?;
            if session.is_some_and(|session| session != header.session) {
                continue;
            }
            if header.sequence == link::READINESS_SEQUENCE {
                if !measuring {
                    session = Some(header.session);
                    handle.audio.blocking_send(bytes)?;
                }
                continue;
            }
            let sequence = usize::try_from(header.sequence)?;
            let expected = packets.get(sequence).context("Wrong packet sequence")?;
            session = Some(header.session);
            if !measuring {
                measuring = true;
                deadline = Instant::now() + measurement_window;
            }
            if role == "initiator" {
                // Compare with the actual sent bytes. Independent sin() calculations
                // on another CPU/toolchain are not a byte-exact codec reference.
                ensure!(bytes == expected, "Echo header mismatch");
            }
            if received.insert(sequence) {
                arrivals.observe(received_at);
                if role == "initiator" {
                    let sent_at = submitted[sequence]
                        .get()
                        .context("Echo before packet submission")?;
                    roundtrip_ms.push(sent_at.elapsed().as_secs_f64() * 1000.0);
                }
                output.receive_with_volume(peer.clone(), &bytes, 100);
                if role == "responder" {
                    let queued_at = Instant::now();
                    handle.audio.blocking_send(bytes)?;
                    maximum_echo_queue_wait = maximum_echo_queue_wait.max(queued_at.elapsed());
                    echo_processing_ms.push(metrics::milliseconds(received_at.elapsed()));
                }
            }
        }
    }
    let maximum_queue_wait = if let Some(thread) = send_thread {
        Some(
            thread
                .join()
                .map_err(|_| anyhow::anyhow!("Sender panicked"))?,
        )
    } else {
        (!received.is_empty()).then_some(maximum_echo_queue_wait)
    };
    std::thread::sleep(Duration::from_millis(750));
    let samples = loopback.finish()?;
    let (score, rms) = tone_score(&samples);
    roundtrip_ms.sort_by(f64::total_cmp);
    let p50 = roundtrip_ms.get(roundtrip_ms.len() / 2).copied();
    let p95 = roundtrip_ms.get(roundtrip_ms.len() * 95 / 100).copied();
    echo_processing_ms.sort_by(f64::total_cmp);
    let echo_processing_p95 = echo_processing_ms
        .get(echo_processing_ms.len() * 95 / 100)
        .copied();
    let validation = (|| -> Result<()> {
        ensure!(received.len() >= 95, "Too many missing voice packets");
        ensure!(
            score > 0.1 && rms > 0.0001,
            "Test tone not detected in this process's audio output"
        );
        if let Some(error) = output.take_error() {
            anyhow::bail!("Playback error: {error}");
        }
        Ok(())
    })();
    let result = serde_json::json!({
        "schema_version": 1,
        "run": run,
        "role": role,
        "revision": revision,
        "version": env!("CARGO_PKG_VERSION"),
        "clean_build": clean_build,
        "passed": validation.is_ok(),
        "packet_session": session.map(|session| format!("{session:016x}")),
        "network_mode": probe_network_name(mode),
        "capture_mode": "process_output",
        "received": received.len(),
        "expected": packets.len(),
        "tone_hz": 997,
        "tone_score": score,
        "rms": rms,
        "path_ready_ms": readiness.map(|elapsed| elapsed.as_secs_f64() * 1000.0),
        "first_packet_since_peer_ms": arrivals.first_since(peer_connected_at),
        "receive_span_ms": arrivals.span(),
        "largest_receive_gap_ms": arrivals.largest_gap(),
        "send_queue_wait_max_ms": maximum_queue_wait.map(metrics::milliseconds),
        "responder_echo_processing_p95_ms": echo_processing_p95,
        "quic_path_samples": metrics::quic_samples(&handle.events, &peer, peer_connected_at),
        "roundtrip_p50_ms": p50,
        "roundtrip_p95_ms": p95,
        "microphone_opened": false
    });
    crate::storage::save_json(&result_path, &result)?;
    let report_line = format!("VOICE_PROBE_RESULT {result}\n");
    eprint!("{report_line}");
    if let Some(recording) = recording {
        drop(output);
        let shutdown = handle.stop_and_wait();
        let export = recording.finish();
        shutdown?;
        export?;
    }
    validation
}

#[test]
#[ignore = "Requires real Windows output and process loopback; emits a quiet tone"]
fn local_two_process_voice_probe() {
    two_process_voice_probe(EndpointMode::Loopback);
}

#[test]
#[ignore = "Opt-in voice probe over direct LAN addresses; emits a quiet tone"]
fn lan_two_process_voice_probe() {
    two_process_voice_probe(EndpointMode::LocalNetwork);
}

fn two_process_voice_probe(mode: EndpointMode) {
    crate::validate_ui_fixture_directory().unwrap();
    let run = campfire_infrastructure::random_id()[..8].to_string();
    let directory = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics/voice-probe-local")
        .join(&run);
    let host_settings = directory.join("Host/DataCampfire/Settings");
    std::fs::create_dir_all(&host_settings).unwrap();
    let host =
        room::start_automatically_approved_fixture(host_settings, "Probe host".into(), None, mode);
    let invite = loop {
        if let room::Event::Ready { invite, .. } =
            host.events.recv_timeout(Duration::from_secs(10)).unwrap()
        {
            break invite;
        }
    };
    let settings = directory.join("settings.json");
    crate::storage::save_json(
        &settings,
        &serde_json::json!({"last_invite":invite.encode().unwrap()}),
    )
    .unwrap();
    let spawn = |role: &str| {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "voice_probe::peer_voice_probe",
                "--ignored",
                "--nocapture",
            ])
            .env("CAMPFIRE_PROBE_ROLE", role)
            .env("CAMPFIRE_PROBE_RUN", &run)
            .env("CAMPFIRE_PROBE_SETTINGS", &settings)
            .env("CAMPFIRE_PROBE_NETWORK_MODE", probe_network_name(mode))
            .env("CAMPFIRE_TEST_PROFILE", peer_profile(&run, role))
            .spawn()
            .unwrap()
    };
    let mut responder = spawn("responder");
    let mut initiator = spawn("initiator");
    let a = initiator.wait().unwrap();
    let b = responder.wait().unwrap();
    assert!(a.success() && b.success(), "Voice processes failed");
}
