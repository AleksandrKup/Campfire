use campfire_application::devices::GraphicsAdapter;
pub(in crate::media) use campfire_application::screen_share::EncoderMode;

#[cfg(feature = "test-support")]
pub(crate) mod tests;

pub(crate) fn encoder_label(mode: EncoderMode) -> &'static str {
    match mode {
        #[cfg(windows)]
        EncoderMode::Hardware => "Аппаратный H.264 · Media Foundation",
        #[cfg(target_os = "linux")]
        EncoderMode::Hardware => "Аппаратный H.264 · NVENC / VA-API",
        EncoderMode::Automatic => "Автоматически · H.265 / H.264",
        EncoderMode::HardwareHevc => "Аппаратный H.265 · HEVC",
        EncoderMode::Software => "Программный H.264 · OpenH264",
    }
}

pub(super) fn encoder_kind(mode: EncoderMode) -> moq_video::encode::Kind {
    match mode {
        EncoderMode::Hardware | EncoderMode::HardwareHevc | EncoderMode::Automatic => {
            moq_video::encode::Kind::Hardware
        }
        EncoderMode::Software => moq_video::encode::Kind::Software,
    }
}

#[cfg(windows)]
pub fn adapters() -> anyhow::Result<Vec<GraphicsAdapter>> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIFactory1,
    };
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;
    let mut result = Vec::new();
    for index in 0..64 {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => return Ok(result),
            Err(error) => return Err(error.into()),
        };
        let description = unsafe { adapter.GetDesc1() }?;
        let end = description
            .Description
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(description.Description.len());
        result.push(GraphicsAdapter {
            name: String::from_utf16_lossy(&description.Description[..end]),
            dedicated_mebibytes: (description.DedicatedVideoMemory / (1024 * 1024)) as u64,
            software: description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
        });
    }
    anyhow::bail!("Слишком много графических адаптеров")
}

#[cfg(target_os = "linux")]
pub fn adapters() -> anyhow::Result<Vec<GraphicsAdapter>> {
    use std::fs;
    let entries = match fs::read_dir("/sys/class/drm") {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut adapters = Vec::new();
    for entry in entries {
        let entry = entry?;
        let node = entry.file_name().to_string_lossy().into_owned();
        if !node.starts_with("renderD") {
            continue;
        }
        let device = entry.path().join("device");
        let driver = fs::read_link(device.join("driver")).ok().and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
        let dedicated_mebibytes = fs::read_to_string(device.join("mem_info_vram_total"))
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(0)
            / (1024 * 1024);
        adapters.push(GraphicsAdapter {
            name: driver.map_or_else(|| node.clone(), |driver| format!("{node} · {driver}")),
            dedicated_mebibytes,
            software: false,
        });
    }
    adapters.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(adapters)
}
