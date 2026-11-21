use super::{HEIGHT, WIDTH};
use anyhow::{Context, Result, ensure};
use moq_video::frame::d3d11::Texture;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use windows::{
    Win32::Graphics::{
        Direct3D::D3D_DRIVER_TYPE_HARDWARE,
        Direct3D11::*,
        Dxgi::{self, Common::*},
    },
    core::{HSTRING, Interface},
};

#[derive(Clone, Copy)]
pub(super) enum SurfaceRole {
    Input,
    Output,
}
impl SurfaceRole {
    fn name(self, id: u128) -> HSTRING {
        let suffix = match self {
            Self::Input => "input",
            Self::Output => "output",
        };
        HSTRING::from(format!(r"Local\Campfire-Q10-{id}-{suffix}"))
    }
}

pub(super) fn hardware_device() -> Result<ID3D11Device> {
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.context("Missing hardware D3D11 device")
}

pub(super) struct SharedTexture {
    pub(super) texture: ID3D11Texture2D,
    _export: OwnedHandle,
}

impl SharedTexture {
    pub(super) fn new(
        device: &ID3D11Device,
        id: u128,
        role: SurfaceRole,
        luma: u8,
    ) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: WIDTH,
            Height: HEIGHT,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX)
                .0 as u32,
            ..Default::default()
        };
        let plane = (WIDTH * HEIGHT) as usize;
        let mut pixels = vec![128u8; plane + plane / 2];
        pixels[..plane].fill(luma);
        let initial = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: WIDTH,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        unsafe {
            device.CreateTexture2D(&desc, Some(&initial), Some(&mut texture))?;
        }
        let texture = texture.context("Missing shared NV12 texture")?;
        let resource: Dxgi::IDXGIResource1 = texture.cast()?;
        let access = Dxgi::DXGI_SHARED_RESOURCE_READ.0 | Dxgi::DXGI_SHARED_RESOURCE_WRITE.0;
        let handle = unsafe { resource.CreateSharedHandle(None, access, &role.name(id))? };
        Ok(Self {
            texture,
            _export: unsafe { OwnedHandle::from_raw_handle(handle.0) },
        })
    }
}

fn description(texture: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = Default::default();
    unsafe { texture.GetDesc(&mut desc) };
    desc
}

fn acquire(texture: &ID3D11Texture2D, key: u64) -> Result<Dxgi::IDXGIKeyedMutex> {
    let mutex: Dxgi::IDXGIKeyedMutex = texture.cast()?;
    // WAIT_TIMEOUT and WAIT_ABANDONED are positive HRESULTs. The generated
    // Result<()> projection discards those codes, so inspect the ABI result.
    let status = unsafe { (mutex.vtable().AcquireSync)(mutex.as_raw(), key, 5_000) };
    ensure!(status.0 == 0, "Shared texture acquire returned {status:?}");
    Ok(mutex)
}

pub(super) fn transfer(native: &Texture, id: u128, role: SurfaceRole) -> Result<()> {
    let device: ID3D11Device1 = native.device().cast()?;
    let access = match role {
        SurfaceRole::Input => Dxgi::DXGI_SHARED_RESOURCE_READ.0,
        SurfaceRole::Output => {
            Dxgi::DXGI_SHARED_RESOURCE_READ.0 | Dxgi::DXGI_SHARED_RESOURCE_WRITE.0
        }
    };
    let shared: ID3D11Texture2D =
        unsafe { device.OpenSharedResourceByName(&role.name(id), access) }
            .context("Open named NV12 texture")?;
    for texture in [&shared, native.texture()] {
        let desc = description(texture);
        ensure!(
            (
                desc.Width,
                desc.Height,
                desc.Format,
                desc.ArraySize,
                desc.MipLevels
            ) == (WIDTH, HEIGHT, DXGI_FORMAT_NV12, 1, 1),
            "Expected one 4K NV12 texture"
        );
    }
    let context = unsafe { device.GetImmediateContext()? };
    let mutex = acquire(&shared, 0)?;
    unsafe {
        match role {
            SurfaceRole::Input => context.CopyResource(native.texture(), &shared),
            SurfaceRole::Output => context.CopyResource(&shared, native.texture()),
        }
        context.Flush();
        mutex
            .ReleaseSync(1)
            .context("Release shared texture to the parent")?;
    }
    Ok(())
}

pub(super) fn read_luma(device: &ID3D11Device, output: &ID3D11Texture2D) -> Result<u8> {
    // Final assertion only. The encoder and decoder exchange textures on GPU.
    let desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        BindFlags: 0,
        MiscFlags: 0,
        ..description(output)
    };
    let mut staging = None;
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut staging))?;
    }
    let staging = staging.context("Missing staging texture")?;
    let context = unsafe { device.GetImmediateContext()? };
    let mutex = acquire(output, 1)?;
    unsafe {
        context.CopyResource(&staging, output);
        context.Flush();
        mutex.ReleaseSync(2)?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let luma = *mapped.pData.cast::<u8>();
        context.Unmap(&staging, 0);
        Ok(luma)
    }
}
