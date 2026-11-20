use super::run_mesh_scenario;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::FILETIME,
    System::{
        ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
    },
};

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

#[derive(Clone, Serialize)]
struct Sample {
    round: u16,
    elapsed_milliseconds: u128,
    handles: u32,
    private_bytes: usize,
    working_set_bytes: usize,
    processor_milliseconds: u64,
}
impl Sample {
    fn read(round: u16, started: Instant) -> Result<Self> {
        let process = unsafe { GetCurrentProcess() };
        let mut handles = 0;
        unsafe { GetProcessHandleCount(process, &mut handles) }?;
        let mut memory = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let size = memory.cb;
        ensure!(
            unsafe {
                K32GetProcessMemoryInfo(
                    process,
                    (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX)
                        .cast::<PROCESS_MEMORY_COUNTERS>(),
                    size,
                )
            }
            .as_bool(),
            "Не удалось получить память тестового процесса"
        );
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }?;
        let ticks =
            |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        Ok(Self {
            round,
            elapsed_milliseconds: started.elapsed().as_millis(),
            handles,
            private_bytes: memory.PrivateUsage,
            working_set_bytes: memory.WorkingSetSize,
            processor_milliseconds: ticks(kernel).saturating_add(ticks(user)) / 10_000,
        })
    }
}

#[test]
#[ignore = "Explicit repeated loopback sessions and current-process resource sampling; no real devices"]
fn repeated_sessions_release_transport_resources() -> Result<()> {
    let config = Config::load()?;
    let started = Instant::now();
    // Warm up TLS/codec/allocator caches at the same load before the baseline.
    for _ in 0..2 {
        run_mesh_scenario(config.peers);
    }
    std::thread::sleep(Duration::from_millis(config.settle_milliseconds));
    let baseline = Sample::read(0, started)?;
    let mut samples = vec![baseline.clone()];
    println!("CAMPFIRE_SOAK_SAMPLE {}", serde_json::to_string(&baseline)?);
    for round in 1..=config.rounds {
        run_mesh_scenario(config.peers);
        std::thread::sleep(Duration::from_millis(config.settle_milliseconds));
        let sample = Sample::read(round, started)?;
        println!("CAMPFIRE_SOAK_SAMPLE {}", serde_json::to_string(&sample)?);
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
