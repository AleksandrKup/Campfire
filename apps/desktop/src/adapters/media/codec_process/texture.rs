use super::TextureInfo;
use anyhow::{Context, Result, ensure};
use moq_video::{I420, Size, frame::d3d11::Texture};
use std::{
    collections::HashMap,
    os::windows::io::{FromRawHandle, OwnedHandle},
    sync::Mutex,
};
use windows::{
    Win32::{
        Foundation::LUID,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{self, Common::*},
        },
    },
    core::{HSTRING, Interface},
};

#[allow(
    dead_code,
    reason = "The Iced renderer will access native decoded surfaces through this port"
)]
pub(crate) trait NativePicture {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn device(&self) -> &ID3D11Device;
    fn texture(&self) -> &ID3D11Texture2D;
}
impl NativePicture for Texture {
    fn width(&self) -> u32 {
        self.width()
    }
    fn height(&self) -> u32 {
        self.height()
    }
    fn device(&self) -> &ID3D11Device {
        self.device()
    }
    fn texture(&self) -> &ID3D11Texture2D {
        self.texture()
    }
}
fn name(id: u128) -> HSTRING {
    format!("Local\\Campfire-video-{id:032x}").into()
}
fn allocate(device: &ID3D11Device, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let mut texture = None;
    unsafe {
        device.CreateTexture2D(desc, None, Some(&mut texture))?;
    }
    texture.context("Не удалось выделить текстуру")
}
fn description(texture: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = Default::default();
    unsafe { texture.GetDesc(&mut desc) };
    desc
}
fn copy(
    device: &ID3D11Device,
    shared: &ID3D11Texture2D,
    from: &ID3D11Texture2D,
    to: &ID3D11Texture2D,
    key: u64,
) -> Result<()> {
    let context = unsafe { device.GetImmediateContext()? };
    let mutex: Dxgi::IDXGIKeyedMutex = shared.cast()?;
    unsafe {
        let status = (mutex.vtable().AcquireSync)(mutex.as_raw(), key, 5000);
        ensure!(status.0 == 0, "Истекло ожидание видеотекстуры ({status:?})");
        context.CopyResource(to, from);
        context.Flush();
        mutex.ReleaseSync(1 - key)?;
    }
    Ok(())
}
pub(super) struct Export {
    info: TextureInfo,
    device: ID3D11Device,
    shared: ID3D11Texture2D,
    _handle: OwnedHandle,
}
impl Export {
    pub(super) fn publish(slot: &mut Option<Self>, source: &Texture) -> Result<TextureInfo> {
        if slot.as_ref().is_none_or(|s| {
            s.device != *source.device()
                || (s.info.width, s.info.height) != (source.width(), source.height())
        }) {
            let desc = description(source.texture());
            ensure!(
                desc.Format == DXGI_FORMAT_NV12 && desc.MipLevels == 1 && desc.ArraySize == 1,
                "Ожидалась текстура NV12"
            );
            let desc = D3D11_TEXTURE2D_DESC {
                MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE
                    | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX)
                    .0 as u32,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..desc
            };
            let shared = allocate(source.device(), &desc)?;
            let id = rand::random();
            let resource: Dxgi::IDXGIResource1 = shared.cast()?;
            let handle = unsafe {
                resource.CreateSharedHandle(
                    None,
                    Dxgi::DXGI_SHARED_RESOURCE_READ.0 | Dxgi::DXGI_SHARED_RESOURCE_WRITE.0,
                    &name(id),
                )?
            };
            let handle = unsafe { OwnedHandle::from_raw_handle(handle.0) };
            let device: Dxgi::IDXGIDevice = source.device().cast()?;
            let adapter = unsafe { device.GetAdapter()?.GetDesc()?.AdapterLuid };
            *slot = Some(Self {
                info: TextureInfo {
                    id,
                    width: desc.Width,
                    height: desc.Height,
                    adapter_low: adapter.LowPart,
                    adapter_high: adapter.HighPart,
                },
                device: source.device().clone(),
                shared,
                _handle: handle,
            });
        }
        let export = slot.as_ref().unwrap();
        copy(
            &export.device,
            &export.shared,
            source.texture(),
            &export.shared,
            0,
        )?;
        Ok(export.info)
    }
}
pub(super) struct Import {
    info: TextureInfo,
    device: ID3D11Device,
    shared: ID3D11Texture2D,
}

#[derive(Default)]
pub(crate) struct PresentationDevices {
    devices: Mutex<HashMap<(u32, i32), ID3D11Device>>,
}

impl PresentationDevices {
    fn device(&self, adapter_luid: LUID) -> Result<ID3D11Device> {
        let mut devices = self.devices.lock().unwrap();
        let adapter_key = (adapter_luid.LowPart, adapter_luid.HighPart);
        if let Some(device) = devices.get(&adapter_key)
            && unsafe { device.GetDeviceRemovedReason() }.is_ok()
        {
            return Ok(device.clone());
        }

        let factory: Dxgi::IDXGIFactory4 = unsafe { Dxgi::CreateDXGIFactory1()? };
        let adapter: Dxgi::IDXGIAdapter = unsafe { factory.EnumAdapterByLuid(adapter_luid)? };
        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                Default::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
        }
        let device = device.context("Нет устройства D3D11")?;
        let context = unsafe { device.GetImmediateContext()? };
        let multithread: ID3D11Multithread = context.cast()?;
        unsafe {
            let _ = multithread.SetMultithreadProtected(true);
        }
        devices.insert(adapter_key, device.clone());
        Ok(device)
    }
}

impl Import {
    pub(super) fn frame(
        slot: &mut Option<Self>,
        info: TextureInfo,
        devices: &PresentationDevices,
    ) -> Result<OwnedPicture> {
        crate::media::video::validate_dimensions(info.width, info.height)?;
        if slot.as_ref().is_none_or(|s| s.info != info) {
            let device = devices.device(LUID {
                LowPart: info.adapter_low,
                HighPart: info.adapter_high,
            })?;
            let device1: ID3D11Device1 = device.cast()?;
            let shared: ID3D11Texture2D = unsafe {
                device1
                    .OpenSharedResourceByName(&name(info.id), Dxgi::DXGI_SHARED_RESOURCE_READ.0)?
            };
            let desc = description(&shared);
            ensure!(
                (
                    desc.Width,
                    desc.Height,
                    desc.Format,
                    desc.ArraySize,
                    desc.MipLevels
                ) == (info.width, info.height, DXGI_FORMAT_NV12, 1, 1),
                "Неверные размеры общей текстуры"
            );
            *slot = Some(Self {
                info,
                device,
                shared,
            });
        }
        let import = slot.as_ref().unwrap();
        // The shared transport texture is shader-readable. A video processor input
        // view needs a compatible bind mode on the private presentation texture.
        let support = unsafe { import.device.CheckFormatSupport(DXGI_FORMAT_NV12)? };
        let presentation_bind = if support & D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32 != 0 {
            D3D11_BIND_RENDER_TARGET.0 as u32
        } else {
            0
        };
        let private = allocate(
            &import.device,
            &D3D11_TEXTURE2D_DESC {
                MiscFlags: 0,
                BindFlags: presentation_bind,
                ..description(&import.shared)
            },
        )?;
        copy(&import.device, &import.shared, &import.shared, &private, 1)?;
        Ok(OwnedPicture {
            device: import.device.clone(),
            texture: private,
            size: Size::new(info.width, info.height),
        })
    }
}

pub(crate) struct OwnedPicture {
    device: ID3D11Device,
    texture: ID3D11Texture2D,
    size: Size,
}
impl NativePicture for OwnedPicture {
    fn width(&self) -> u32 {
        self.size.width
    }
    fn height(&self) -> u32 {
        self.size.height
    }
    fn device(&self) -> &ID3D11Device {
        &self.device
    }
    fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }
}
impl OwnedPicture {
    pub(crate) fn download(&self) -> Result<I420> {
        let staging = allocate(
            &self.device,
            &D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..description(&self.texture)
            },
        )?;
        let context = unsafe { self.device.GetImmediateContext()? };
        let (w, h) = (self.size.width as usize, self.size.height as usize);
        let mut bytes = vec![0; w * h * 3 / 2];
        unsafe {
            context.CopyResource(&staging, &self.texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            if pitch < w || mapped.pData.is_null() {
                context.Unmap(&staging, 0);
                anyhow::bail!("Неверный шаг видеоплоскости")
            }
            let base = mapped.pData.cast::<u8>();
            for row in 0..h {
                std::ptr::copy_nonoverlapping(
                    base.add(row * pitch),
                    bytes.as_mut_ptr().add(row * w),
                    w,
                );
            }
            let (u, v) = bytes[w * h..].split_at_mut(w * h / 4);
            for row in 0..h / 2 {
                let chroma = std::slice::from_raw_parts(base.add((h + row) * pitch), w);
                for (col, pair) in chroma.as_chunks::<2>().0.iter().enumerate() {
                    u[row * w / 2 + col] = pair[0];
                    v[row * w / 2 + col] = pair[1];
                }
            }
            context.Unmap(&staging, 0);
        }
        Ok(I420::new(self.size, bytes)?)
    }
}
