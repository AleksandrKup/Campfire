//! Repeated synthetic hardware sessions in one retained hidden graphics context.
use super::{egui, glow, tests::verify_native_presentation};
use crate::process_resources::ProcessSample;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND,
            DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
            DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory1,
        },
        System::Threading::{GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources},
    },
    core::Interface,
};
use winit::platform::windows::EventLoopBuilderExtWindows;

const WARMUP_ROUNDS: u16 = 16;
const MAXIMUM_HANDLE_GROWTH: u32 = 32;
const MAXIMUM_THREAD_GROWTH: u32 = 8;
const MAXIMUM_PRIVATE_GROWTH: usize = 64 * 1024 * 1024;
const MAXIMUM_GRAPHICS_GROWTH: u64 = 128 * 1024 * 1024;
const MAXIMUM_GUI_GROWTH: u32 = 8;

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    rounds: u16,
    settle_milliseconds: u64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            rounds: 12,
            settle_milliseconds: 750,
        }
    }
}
impl Config {
    fn validate(&self) -> Result<()> {
        ensure!(
            (2..=1000).contains(&self.rounds),
            "Число GPU-циклов должно быть от 2 до 1000"
        );
        ensure!(
            self.settle_milliseconds <= 10000,
            "Пауза GPU-замера превышает 10 секунд"
        );
        Ok(())
    }
    fn load() -> Result<Self> {
        let config: Self = match std::env::var("CAMPFIRE_GPU_SOAK_CONFIG") {
            Ok(json) => {
                serde_json::from_str(&json).context("Некорректный CAMPFIRE_GPU_SOAK_CONFIG")?
            }
            Err(std::env::VarError::NotPresent) => Self::default(),
            Err(error) => return Err(error.into()),
        };
        config.validate()?;
        Ok(config)
    }
}

#[derive(Clone, Serialize)]
struct GraphicsSample {
    #[serde(flatten)]
    process: ProcessSample,
    threads: u32,
    handle_types: crate::process_resources::handle_types::HandleTypes,
    graphics_adapters: u32,
    graphics_local_bytes: u64,
    graphics_nonlocal_bytes: u64,
    gui_user_objects: u32,
    gui_gdi_objects: u32,
}
impl GraphicsSample {
    fn read(round: u16, started: Instant) -> Result<Self> {
        // Drop the temporary DXGI factory and adapter interfaces before sampling handles.
        let (graphics_adapters, graphics_local_bytes, graphics_nonlocal_bytes) = graphics_usage()?;
        let threads = crate::process_resources::current_process_thread_count()?;
        let handle_types = crate::process_resources::handle_types::HandleTypes::read()?;
        let process = unsafe { GetCurrentProcess() };
        let gui_user_objects = unsafe { GetGuiResources(process, GR_USEROBJECTS) };
        ensure!(
            gui_user_objects > 0,
            "Не удалось подтвердить USER-счётчик скрытого окна стенда"
        );
        Ok(Self {
            process: ProcessSample::read(round, started)?,
            threads,
            handle_types,
            graphics_adapters,
            graphics_local_bytes,
            graphics_nonlocal_bytes,
            gui_user_objects,
            gui_gdi_objects: unsafe { GetGuiResources(process, GR_GDIOBJECTS) },
        })
    }
}

fn graphics_usage() -> Result<(u32, u64, u64)> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
    let mut adapter_count = 0u32;
    let mut local_bytes = 0u64;
    let mut nonlocal_bytes = 0u64;
    for index in 0..64 {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => {
                ensure!(
                    adapter_count > 0,
                    "Нет аппаратного адаптера с DXGI-счётчиками памяти"
                );
                return Ok((adapter_count, local_bytes, nonlocal_bytes));
            }
            Err(error) => return Err(error.into()),
        };
        let description = unsafe { adapter.GetDesc1() }?;
        if description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let adapter: IDXGIAdapter3 = adapter.cast().context("DXGI 1.4 недоступен")?;
        let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let mut nonlocal = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe {
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local)?;
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut nonlocal)?;
        }
        local_bytes = local_bytes
            .checked_add(local.CurrentUsage)
            .context("Переполнение локальной видеопамяти")?;
        nonlocal_bytes = nonlocal_bytes
            .checked_add(nonlocal.CurrentUsage)
            .context("Переполнение общей видеопамяти")?;
        adapter_count += 1;
    }
    anyhow::bail!("Слишком много графических адаптеров")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
struct ResourceLevels {
    handles: u32,
    threads: u32,
    private_bytes: usize,
    graphics_local_bytes: u64,
    graphics_nonlocal_bytes: u64,
    gui_user_objects: u32,
    gui_gdi_objects: u32,
}
impl ResourceLevels {
    fn from_sample(sample: &GraphicsSample) -> Self {
        Self {
            handles: sample.process.handles,
            threads: sample.threads,
            private_bytes: sample.process.private_bytes,
            graphics_local_bytes: sample.graphics_local_bytes,
            graphics_nonlocal_bytes: sample.graphics_nonlocal_bytes,
            gui_user_objects: sample.gui_user_objects,
            gui_gdi_objects: sample.gui_gdi_objects,
        }
    }
    fn high_water(samples: &[GraphicsSample]) -> Result<Self> {
        ensure!(!samples.is_empty(), "Нет выборок для оценки ресурсов");
        let mut result = Self::default();
        for sample in samples {
            let levels = Self::from_sample(sample);
            result.handles = result.handles.max(levels.handles);
            result.threads = result.threads.max(levels.threads);
            result.private_bytes = result.private_bytes.max(levels.private_bytes);
            result.graphics_local_bytes =
                result.graphics_local_bytes.max(levels.graphics_local_bytes);
            result.graphics_nonlocal_bytes = result
                .graphics_nonlocal_bytes
                .max(levels.graphics_nonlocal_bytes);
            result.gui_user_objects = result.gui_user_objects.max(levels.gui_user_objects);
            result.gui_gdi_objects = result.gui_gdi_objects.max(levels.gui_gdi_objects);
        }
        Ok(result)
    }
    fn growth_since(&self, reference: &Self) -> Self {
        Self {
            handles: self.handles.saturating_sub(reference.handles),
            threads: self.threads.saturating_sub(reference.threads),
            private_bytes: self.private_bytes.saturating_sub(reference.private_bytes),
            graphics_local_bytes: self
                .graphics_local_bytes
                .saturating_sub(reference.graphics_local_bytes),
            graphics_nonlocal_bytes: self
                .graphics_nonlocal_bytes
                .saturating_sub(reference.graphics_nonlocal_bytes),
            gui_user_objects: self
                .gui_user_objects
                .saturating_sub(reference.gui_user_objects),
            gui_gdi_objects: self
                .gui_gdi_objects
                .saturating_sub(reference.gui_gdi_objects),
        }
    }
    fn ensure_within_limits(&self) -> Result<()> {
        ensure!(
            self.threads <= MAXIMUM_THREAD_GROWTH,
            "GPU-сеансы: пик роста потоков {}",
            self.threads
        );
        ensure!(
            self.handles <= MAXIMUM_HANDLE_GROWTH,
            "GPU-сеансы: пик роста дескрипторов {}",
            self.handles
        );
        ensure!(
            self.private_bytes <= MAXIMUM_PRIVATE_GROWTH,
            "GPU-сеансы: пик роста private bytes {}",
            self.private_bytes
        );
        ensure!(
            self.graphics_local_bytes <= MAXIMUM_GRAPHICS_GROWTH
                && self.graphics_nonlocal_bytes <= MAXIMUM_GRAPHICS_GROWTH,
            "GPU-сеансы: пик роста видеопамяти local={}, nonlocal={}",
            self.graphics_local_bytes,
            self.graphics_nonlocal_bytes
        );
        ensure!(
            self.gui_user_objects <= MAXIMUM_GUI_GROWTH
                && self.gui_gdi_objects <= MAXIMUM_GUI_GROWTH,
            "GPU-сеансы: пик роста USER={}, GDI={}",
            self.gui_user_objects,
            self.gui_gdi_objects
        );
        Ok(())
    }
}

fn measure_sessions(graphics_context: &glow::Context, config: Config) -> Result<()> {
    let started = Instant::now();
    let cold = GraphicsSample::read(0, started)?;
    println!(
        "CAMPFIRE_GPU_WARMUP_SAMPLE {}",
        serde_json::to_string(&cold)?
    );
    let mut warmup_samples = vec![cold];
    for round in 1..=WARMUP_ROUNDS {
        verify_native_presentation(graphics_context)?;
        thread::sleep(Duration::from_millis(config.settle_milliseconds));
        let sample = GraphicsSample::read(round, started)?;
        ensure!(
            sample.graphics_adapters == warmup_samples[0].graphics_adapters,
            "Состав GPU изменился во время прогрева"
        );
        println!(
            "CAMPFIRE_GPU_WARMUP_SAMPLE {}",
            serde_json::to_string(&sample)?
        );
        warmup_samples.push(sample);
    }
    // Allocator/driver retained memory oscillates even after a session closes.
    // Use the observed warm-window ceiling, then check every measured ceiling.
    // This keeps the same limits while detecting a late peak or continued leak.
    let reference = ResourceLevels::high_water(&warmup_samples)?;
    let mut baseline = warmup_samples.last().context("Нет прогрева GPU")?.clone();
    baseline.process.round = 0;
    let mut samples = vec![baseline.clone()];
    println!(
        "CAMPFIRE_GPU_SOAK_SAMPLE {}",
        serde_json::to_string(&baseline)?
    );
    for round in 1..=config.rounds {
        verify_native_presentation(graphics_context)?;
        thread::sleep(Duration::from_millis(config.settle_milliseconds));
        let sample = GraphicsSample::read(round, started)?;
        ensure!(
            sample.graphics_adapters == baseline.graphics_adapters,
            "Состав GPU изменился во время проверки"
        );
        println!(
            "CAMPFIRE_GPU_SOAK_SAMPLE {}",
            serde_json::to_string(&sample)?
        );
        samples.push(sample);
    }
    let observed = ResourceLevels::high_water(&samples[1..])?;
    let peak_growth = observed.growth_since(&reference);
    let final_levels = ResourceLevels::from_sample(samples.last().context("Нет GPU-измерений")?);
    let final_growth = final_levels.growth_since(&reference);
    let cold_to_final = final_levels.growth_since(&ResourceLevels::from_sample(&warmup_samples[0]));
    let warm_end_to_final = final_levels.growth_since(&ResourceLevels::from_sample(&baseline));
    println!(
        "CAMPFIRE_GPU_SOAK {}",
        serde_json::to_string(&serde_json::json!({
            "schema_version":2, "config":config, "warmup_rounds":WARMUP_ROUNDS,
            "handle_type_scope":"current-process PSS category counts only; no names, handle values, process identifiers, memory or thread contexts",
            "warmup_samples":warmup_samples, "warmup_high_water":reference,
            "measured_high_water":observed, "peak_growth":peak_growth, "final_growth":final_growth,
            "growth_reference":"maximum post-close values across the complete recorded warmup window",
            "cold_to_final_growth":cold_to_final, "warm_end_to_final_growth":warm_end_to_final,
            "samples":samples, "input_frames_per_session":60, "minimum_presented_frames_per_session":55,
            "debug_assertions":cfg!(debug_assertions), "width":3840, "height":2160,
            "thread_growth_limit":MAXIMUM_THREAD_GROWTH, "handle_growth_limit":MAXIMUM_HANDLE_GROWTH, "private_growth_limit_bytes":MAXIMUM_PRIVATE_GROWTH,
            "graphics_growth_limit_bytes":MAXIMUM_GRAPHICS_GROWTH, "gui_growth_limit":MAXIMUM_GUI_GROWTH,
            "scope":"synthetic hardware H264 encode/decode and native/fallback D3D11/OpenGL presentation; retained hidden context; no capture, WASAPI, live room or WAN",
            "graphics_memory_scope":"current-process DXGI usage, node 0 of each hardware adapter; no adapter identifiers"
        }))?
    );
    peak_growth.ensure_within_limits()
}

#[test]
#[ignore = "Explicit repeated hardware 4K codec/native GL sessions with process/DXGI resource counters; no capture or microphone"]
fn repeated_hardware_video_sessions_release_resources() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let config = Config::load()?;
    let result = Arc::new(Mutex::new(None));
    let report = result.clone();
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_visible(false)
            .with_inner_size([64.0, 64.0]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire — освобождение видеоресурсов",
        options,
        Box::new(move |creation| {
            let checked = creation
                .gl
                .as_ref()
                .context("Нет OpenGL-контекста")
                .and_then(|graphics_context| measure_sessions(graphics_context, config));
            *report.lock().unwrap() = Some(checked);
            Ok(Box::new(HiddenSoakWindow))
        }),
    )
    .map_err(|error| anyhow::anyhow!("GPU-стенд: {error}"))?;
    result
        .lock()
        .unwrap()
        .take()
        .context("GPU-стенд не выполнил измерения")?
}
struct HiddenSoakWindow;
impl eframe::App for HiddenSoakWindow {
    fn ui(&mut self, interface: &mut egui::Ui, _: &mut eframe::Frame) {
        interface
            .ctx()
            .send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

#[test]
fn graphics_soak_configuration_rejects_unbounded_or_unknown_operations() {
    for json in [
        r#"{"rounds":0}"#,
        r#"{"rounds":1001}"#,
        r#"{"settle_milliseconds":10001}"#,
    ] {
        assert!(
            serde_json::from_str::<Config>(json)
                .unwrap()
                .validate()
                .is_err()
        );
    }
    assert!(serde_json::from_str::<Config>(r#"{"capture_microphone":true}"#).is_err());
    let default: Config = serde_json::from_str("{}").unwrap();
    default.validate().unwrap();
    assert_eq!(default.rounds, 12);
}

#[test]
fn warm_cache_oscillation_uses_the_recorded_ceiling_instead_of_one_low_sample() {
    let reference = ResourceLevels::high_water(&[
        metric_sample(405, 548),
        metric_sample(545, 548),
        metric_sample(478, 548),
    ])
    .unwrap();
    let observed = ResourceLevels::high_water(&[
        metric_sample(410, 548),
        metric_sample(520, 548),
        metric_sample(560, 548),
    ])
    .unwrap();
    let growth = observed.growth_since(&reference);
    assert_eq!(growth.private_bytes, 15 * 1024 * 1024);
    growth.ensure_within_limits().unwrap();
    assert!(ResourceLevels::high_water(&[]).is_err());
}
#[test]
fn a_late_memory_peak_still_fails_even_when_the_last_sample_recovers() {
    let reference =
        ResourceLevels::high_water(&[metric_sample(405, 548), metric_sample(545, 548)]).unwrap();
    let measured = [metric_sample(700, 548), metric_sample(405, 548)];
    assert!(
        ResourceLevels::from_sample(&measured[1])
            .growth_since(&reference)
            .ensure_within_limits()
            .is_ok()
    );
    assert!(
        ResourceLevels::high_water(&measured)
            .unwrap()
            .growth_since(&reference)
            .ensure_within_limits()
            .is_err()
    );
}
#[test]
fn increasing_handle_counts_are_not_hidden_by_a_longer_warmup() {
    let reference =
        ResourceLevels::high_water(&[metric_sample(405, 500), metric_sample(405, 596)]).unwrap();
    let observed =
        ResourceLevels::high_water(&[metric_sample(405, 602), metric_sample(405, 666)]).unwrap();
    let growth = observed.growth_since(&reference);
    assert_eq!(growth.handles, 70);
    assert!(growth.ensure_within_limits().is_err());
}
fn metric_sample(private_mebibytes: usize, handles: u32) -> GraphicsSample {
    GraphicsSample {
        process: ProcessSample {
            round: 0,
            elapsed_milliseconds: 0,
            handles,
            private_bytes: private_mebibytes * 1024 * 1024,
            working_set_bytes: 0,
            processor_milliseconds: 0,
        },
        threads: 2,
        handle_types: Default::default(),
        graphics_adapters: 1,
        graphics_local_bytes: 0,
        graphics_nonlocal_bytes: 0,
        gui_user_objects: 18,
        gui_gdi_objects: 13,
    }
}
