//! Opt-in whole-process load sampling. Retains metric counters, never endpoints.
use crate::process_resources::{ProcessSample, current_process_thread_count};
use anyhow::{Context, Result, ensure};
use iroh::metrics::SocketMetrics;
use serde::Serialize;
use std::{
    sync::{Arc, Mutex, OnceLock, Weak, mpsc},
    thread,
    time::{Duration, Instant},
};

const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);
static ACTIVE: OnceLock<Mutex<Option<Weak<SessionState>>>> = OnceLock::new();

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Setup,
    MeshReady,
    ChatReady,
    VoiceReady,
    FilesReady,
    MediaReady,
    CreatorLeft,
    Closed,
}
#[derive(Clone, Serialize)]
struct PhaseStamp {
    phase: Phase,
    elapsed_milliseconds: u128,
}
struct SessionState {
    started: Instant,
    counters: Mutex<Vec<Arc<SocketMetrics>>>,
    phases: Mutex<Vec<PhaseStamp>>,
}
fn active() -> Option<Arc<SessionState>> {
    ACTIVE.get()?.lock().unwrap().as_ref()?.upgrade()
}
pub(crate) fn register_endpoint(endpoint: &iroh::Endpoint) {
    if let Some(state) = active() {
        state
            .counters
            .lock()
            .unwrap()
            .push(endpoint.metrics().socket.clone());
    }
}
pub(crate) fn record_phase(phase: Phase) {
    if let Some(state) = active() {
        state.phases.lock().unwrap().push(PhaseStamp {
            phase,
            elapsed_milliseconds: state.started.elapsed().as_millis(),
        });
    }
}

#[derive(Clone, Default, Serialize)]
struct Traffic {
    registered_endpoints: usize,
    sent_udp_bytes: u64,
    received_udp_bytes: u64,
    relay_bytes: u64,
}
impl SessionState {
    fn traffic(&self) -> Traffic {
        let counters = self.counters.lock().unwrap();
        let mut result = Traffic {
            registered_endpoints: counters.len(),
            ..Default::default()
        };
        for endpoint in counters.iter() {
            result.sent_udp_bytes = result
                .sent_udp_bytes
                .saturating_add(endpoint.send_ipv4.get())
                .saturating_add(endpoint.send_ipv6.get());
            result.received_udp_bytes = result
                .received_udp_bytes
                .saturating_add(endpoint.recv_data_ipv4.get())
                .saturating_add(endpoint.recv_data_ipv6.get());
            result.relay_bytes = result
                .relay_bytes
                .saturating_add(endpoint.send_relay.get())
                .saturating_add(endpoint.recv_data_relay.get());
        }
        result
    }
}
#[derive(Clone, Serialize)]
struct LoadSample {
    #[serde(flatten)]
    process: ProcessSample,
    threads: u32,
    #[serde(flatten)]
    traffic: Traffic,
}
impl LoadSample {
    fn read(round: u16, state: &SessionState) -> Result<Self> {
        let threads = current_process_thread_count()?;
        Ok(Self {
            process: ProcessSample::read(round, state.started)?,
            threads,
            traffic: state.traffic(),
        })
    }
}
struct Session {
    state: Arc<SessionState>,
    stop: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<Result<Vec<LoadSample>>>>,
}
impl Session {
    fn begin() -> Result<Self> {
        let state = Arc::new(SessionState {
            started: Instant::now(),
            counters: Mutex::new(Vec::new()),
            phases: Mutex::new(vec![PhaseStamp {
                phase: Phase::Setup,
                elapsed_milliseconds: 0,
            }]),
        });
        let registry = ACTIVE.get_or_init(|| Mutex::new(None));
        {
            let mut current = registry.lock().unwrap();
            ensure!(
                current.as_ref().and_then(Weak::upgrade).is_none(),
                "Другой нагрузочный профиль уже выполняется"
            );
            *current = Some(Arc::downgrade(&state));
        }
        let (stop, incoming) = mpsc::channel();
        let sampling = state.clone();
        let worker = thread::Builder::new()
            .name("mesh-resource-profile".into())
            .spawn(move || {
                let mut samples: Vec<LoadSample> = Vec::new();
                loop {
                    let round = u16::try_from(samples.len())
                        .context("Слишком много нагрузочных выборок")?;
                    samples.push(LoadSample::read(round, &sampling)?);
                    match incoming.recv_timeout(SAMPLE_INTERVAL) {
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        _ => break,
                    }
                }
                let mut final_sample = LoadSample::read(u16::try_from(samples.len())?, &sampling)?;
                if let Some(last) = samples.last_mut()
                    && final_sample.process.elapsed_milliseconds
                        <= last.process.elapsed_milliseconds
                {
                    final_sample.process.round = last.process.round;
                    *last = final_sample;
                } else {
                    samples.push(final_sample);
                }
                Ok(samples)
            })?;
        Ok(Self {
            state,
            stop: Some(stop),
            worker: Some(worker),
        })
    }
    fn finish(mut self) -> Result<(Vec<LoadSample>, Vec<PhaseStamp>)> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        let samples = self
            .worker
            .take()
            .context("Нет потока выборок")?
            .join()
            .map_err(|_| anyhow::anyhow!("Поток выборок завершился с паникой"))??;
        let phases = self.state.phases.lock().unwrap().clone();
        Ok((samples, phases))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(registry) = ACTIVE.get() {
            let mut current = registry.lock().unwrap();
            if current
                .as_ref()
                .and_then(Weak::upgrade)
                .is_some_and(|state| Arc::ptr_eq(&state, &self.state))
            {
                *current = None;
            }
        }
    }
}

fn profile_mesh(peers: usize) -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let session = Session::begin()?;
    let scenario =
        std::panic::catch_unwind(|| crate::networking::room::load_tests::run_mesh_scenario(peers));
    let (samples, phases) = session.finish()?;
    let completed = scenario.is_ok();
    let final_sample = samples.last().context("Нет нагрузочных выборок")?;
    let counters_valid = samples.len() >= 2
        && final_sample.traffic.registered_endpoints >= peers
        && final_sample.traffic.sent_udp_bytes >= 2 * 1024 * 1024
        && final_sample.traffic.received_udp_bytes >= 2 * 1024 * 1024
        && final_sample.traffic.relay_bytes == 0;
    println!(
        "CAMPFIRE_LOAD_PROFILE {}",
        serde_json::to_string(&serde_json::json!({
            "schema_version":1, "debug_assertions":cfg!(debug_assertions), "peers":peers, "sample_interval_milliseconds":SAMPLE_INTERVAL.as_millis(),
            "samples":samples, "phases":phases, "scenario_completed":completed, "counters_valid":counters_valid,
            "scope":"whole-process loopback mesh, chat, Opus packets, file snapshots, synthetic video packets, creator departure; no devices or WAN",
            "traffic_scope":"sum of Iroh room-service endpoint IPv4/IPv6 UDP payload counters, including file connections and handshake traffic; headers excluded; sent and received are separate"
        }))?
    );
    if let Err(panic) = scenario {
        std::panic::resume_unwind(panic);
    }
    ensure!(
        counters_valid,
        "Нагрузочные счётчики не подтвердили передачу файла и прямой маршрут"
    );
    Ok(())
}

#[test]
#[ignore = "Explicit 11-node loopback CPU/RAM/traffic profile; no capture or microphone"]
fn profile_eleven_peer_mesh() -> Result<()> {
    profile_mesh(11)
}
#[test]
#[ignore = "Explicit 20-node loopback CPU/RAM/traffic profile; no capture or microphone"]
fn profile_twenty_peer_mesh() -> Result<()> {
    profile_mesh(20)
}
#[test]
#[ignore = "Explicit 50-node loopback CPU/RAM/traffic profile; no capture or microphone"]
fn profile_fifty_peer_mesh() -> Result<()> {
    profile_mesh(50)
}

#[test]
fn retaining_only_metric_counters_keeps_closed_endpoint_totals_and_exports_no_identity() {
    let metrics = Arc::new(SocketMetrics::default());
    metrics.send_ipv4.inc_by(120);
    metrics.send_ipv6.inc_by(30);
    metrics.recv_data_ipv4.inc_by(125);
    let state = SessionState {
        started: Instant::now(),
        counters: Mutex::new(vec![metrics.clone()]),
        phases: Mutex::new(Vec::new()),
    };
    drop(metrics);
    let traffic = state.traffic();
    assert_eq!(traffic.sent_udp_bytes, 150);
    assert_eq!(traffic.received_udp_bytes, 125);
    assert_eq!(traffic.registered_endpoints, 1);
    let value = serde_json::to_value(&traffic).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 4);
    assert!(value.get("address").is_none() && value.get("id").is_none());
}
