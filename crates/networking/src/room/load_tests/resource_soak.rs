use super::run_mesh_scenario;
use crate::process_resources::ProcessSample as Sample;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    rounds: u16,
    peers: usize,
    settle_milliseconds: u64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            rounds: 12,
            peers: 4,
            settle_milliseconds: 750,
        }
    }
}
impl Config {
    fn load() -> Result<Self> {
        let config = match std::env::var("CAMPFIRE_SOAK_CONFIG") {
            Ok(json) => serde_json::from_str(&json).context("Некорректный CAMPFIRE_SOAK_CONFIG")?,
            Err(std::env::VarError::NotPresent) => Self::default(),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            (2..=1000).contains(&config.rounds),
            "Число циклов стенда должно быть от 2 до 1000"
        );
        ensure!(
            (3..=50).contains(&config.peers),
            "Число тестовых узлов должно быть от 3 до 50"
        );
        ensure!(
            config.settle_milliseconds <= 10_000,
            "Пауза измерения не должна превышать 10 секунд"
        );
        Ok(config)
    }
}

fn report_sample(sample: &Sample) -> Result<()> {
    println!("CAMPFIRE_SOAK_SAMPLE {}", serde_json::to_string(sample)?);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // Private RSS also includes already freed blocks held in glibc arenas.
        // Observe the allocator without trimming it or changing the pass criteria.
        // SAFETY: mallinfo2 has no arguments and returns a snapshot by value.
        let heap = unsafe { libc::mallinfo2() };
        println!(
            "CAMPFIRE_SOAK_HEAP {}",
            serde_json::json!({
                "round": sample.round,
                "allocated_bytes": heap.uordblks,
                "free_bytes": heap.fordblks,
                "mapped_bytes": heap.hblkhd,
                "free_blocks": heap.ordblks,
                "threads": crate::process_resources::current_process_thread_count().ok(),
            })
        );
    }
    Ok(())
}

pub(crate) fn repeated_sessions_release_transport_resources() -> Result<()> {
    let config = Config::load()?;
    let started = Instant::now();
    // Warm up TLS/codec/allocator caches at the same load before the baseline.
    for _ in 0..2 {
        run_mesh_scenario(config.peers);
    }
    std::thread::sleep(Duration::from_millis(config.settle_milliseconds));
    let baseline = Sample::read(0, started)?;
    let mut samples = vec![baseline.clone()];
    report_sample(&baseline)?;
    for round in 1..=config.rounds {
        run_mesh_scenario(config.peers);
        std::thread::sleep(Duration::from_millis(config.settle_milliseconds));
        let sample = Sample::read(round, started)?;
        report_sample(&sample)?;
        samples.push(sample);
    }
    let final_sample = samples.last().expect("Baseline and measured rounds exist");
    let handle_growth = final_sample.handles.saturating_sub(baseline.handles);
    let private_growth = final_sample
        .private_bytes
        .saturating_sub(baseline.private_bytes);
    println!(
        "CAMPFIRE_SOAK {}",
        serde_json::to_string(&serde_json::json!({
            "schema_version":1, "config":config, "warmup_rounds":2,
            "samples":samples, "final_handle_growth":handle_growth,
            "final_private_growth_bytes":private_growth,
            "handle_growth_limit":32, "private_growth_limit_bytes":64*1024*1024,
            "scope":"loopback transport, Opus packets, file snapshots, synthetic video packets; no WASAPI/GPU/GUI or WAN"
        }))?
    );
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // This is a separate observation after all samples are final. Both
        // thresholds below still use the original, unmodified measurement.
        // SAFETY: malloc_trim is thread-safe and takes only a padding size.
        unsafe { libc::malloc_trim(0) };
        let released = Sample::read(config.rounds, started)?;
        println!(
            "CAMPFIRE_SOAK_AFTER_TRIM {}",
            serde_json::to_string(&released)?
        );
    }
    ensure!(
        handle_growth <= 32,
        "Число дескрипторов после циклов выросло на {handle_growth}; требуется расследование"
    );
    ensure!(
        private_growth <= 64 * 1024 * 1024,
        "Приватная память после циклов выросла на {private_growth} байт; требуется расследование"
    );
    Ok(())
}
