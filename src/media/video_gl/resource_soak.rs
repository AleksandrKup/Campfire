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

const WARMUP_ROUNDS: u16 = 2;
const MAXIMUM_HANDLE_GROWTH: u32 = 32;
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
        let process = unsafe { GetCurrentProcess() };
        let gui_user_objects = unsafe { GetGuiResources(process, GR_USEROBJECTS) };
        ensure!(
            gui_user_objects > 0,
            "Не удалось подтвердить USER-счётчик скрытого окна стенда"
        );
        Ok(Self {
            process: ProcessSample::read(round, started)?,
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

fn measure_sessions(graphics_context: &glow::Context, config: Config) -> Result<()> {
    let started = Instant::now();
    for _ in 0..WARMUP_ROUNDS {
        verify_native_presentation(graphics_context)?;
    }
    thread::sleep(Duration::from_millis(config.settle_milliseconds));
    let baseline = GraphicsSample::read(0, started)?;
    let mut samples = vec![baseline.clone()];
    println!(
        "CAMPFIRE_GPU_SOAK_SAMPLE {}",
        serde_json::to_string(&baseline)?
    );
    for round in 1..=config.rounds {
        verify_native_presentation(graphics_context)?;
        // The fixture synchronizes GL and destroys renderers, textures, codecs and workers.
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
    let last = samples.last().context("Нет GPU-измерений")?;
    let handle_growth = last
        .process
        .handles
        .saturating_sub(baseline.process.handles);
    let private_growth = last
        .process
        .private_bytes
        .saturating_sub(baseline.process.private_bytes);
    let local_growth = last
        .graphics_local_bytes
        .saturating_sub(baseline.graphics_local_bytes);
    let nonlocal_growth = last
        .graphics_nonlocal_bytes
        .saturating_sub(baseline.graphics_nonlocal_bytes);
    let user_growth = last
        .gui_user_objects
        .saturating_sub(baseline.gui_user_objects);
    let gdi_growth = last
        .gui_gdi_objects
        .saturating_sub(baseline.gui_gdi_objects);
    println!(
        "CAMPFIRE_GPU_SOAK {}",
        serde_json::to_string(&serde_json::json!({
            "schema_version":1, "config":config, "warmup_rounds":WARMUP_ROUNDS,
            "samples":samples, "frames_per_session":60, "width":3840, "height":2160,
            "final_handle_growth":handle_growth, "final_private_growth_bytes":private_growth,
            "final_graphics_local_growth_bytes":local_growth,
            "final_graphics_nonlocal_growth_bytes":nonlocal_growth,
            "final_gui_user_growth":user_growth, "final_gui_gdi_growth":gdi_growth,
            "handle_growth_limit":MAXIMUM_HANDLE_GROWTH, "private_growth_limit_bytes":MAXIMUM_PRIVATE_GROWTH,
            "graphics_growth_limit_bytes":MAXIMUM_GRAPHICS_GROWTH, "gui_growth_limit":MAXIMUM_GUI_GROWTH,
            "scope":"synthetic hardware H264 encode/decode and native/fallback D3D11/OpenGL presentation; retained hidden context; no capture, WASAPI, live room or WAN",
            "graphics_memory_scope":"current-process DXGI usage, node 0 of each hardware adapter; no adapter identifiers"
        }))?
    );
    ensure!(
        handle_growth <= MAXIMUM_HANDLE_GROWTH,
        "GPU-сеансы: рост дескрипторов {handle_growth}"
    );
    ensure!(
        private_growth <= MAXIMUM_PRIVATE_GROWTH,
        "GPU-сеансы: рост private bytes {private_growth}"
    );
    ensure!(
        local_growth <= MAXIMUM_GRAPHICS_GROWTH && nonlocal_growth <= MAXIMUM_GRAPHICS_GROWTH,
        "GPU-сеансы: рост видеопамяти local={local_growth}, nonlocal={nonlocal_growth}"
    );
    ensure!(
        user_growth <= MAXIMUM_GUI_GROWTH && gdi_growth <= MAXIMUM_GUI_GROWTH,
        "GPU-сеансы: рост USER={user_growth}, GDI={gdi_growth}"
    );
    Ok(())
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
