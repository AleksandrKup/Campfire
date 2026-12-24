use super::{Sprite, WindowScene};
use anyhow::{Context, Result, ensure};
use std::rc::Rc;
use windows::{
    Win32::{
        Foundation::POINT,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            DirectComposition::*,
            Dxgi::{Common::*, IDXGIDevice, IDXGISurface},
        },
    },
    core::Interface,
};

/// One upload context per decorated window, released with its last layer.
pub(in super::super) struct Surfaces {
    factory: IDCompositionSurfaceFactory,
    context: ID3D11DeviceContext,
}

impl Surfaces {
    pub(super) fn shared(scene: &WindowScene) -> Result<Rc<Self>> {
        if let Some(surfaces) = scene.sprites.borrow().upgrade() {
            return Ok(surfaces);
        }
        let mut device = None;
        let surfaces = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device = device.context("D3D11 sprite upload")?;
            let context = device.GetImmediateContext()?;
            let factory = scene
                .device
                .cast::<IDCompositionDevice2>()?
                .CreateSurfaceFactory(&device.cast::<IDXGIDevice>()?)?;
            Rc::new(Self { factory, context })
        };
        *scene.sprites.borrow_mut() = Rc::downgrade(&surfaces);
        Ok(surfaces)
    }

    pub(super) fn upload(&self, sprite: &Sprite) -> Result<IDCompositionSurface> {
        let (width, height) = (sprite.width, sprite.height);
        ensure!(width > 0 && height > 0);
        let stride = width.checked_mul(4).context("invalid sprite width")?;
        ensure!(stride.checked_mul(height).map(|size| size as usize) == Some(sprite.pixels.len()));
        unsafe {
            let surface = self.factory.CreateSurface(
                width,
                height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?;
            let mut offset = POINT::default();
            let buffer: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
            // The texture may contain other visuals. Honor the supplied atlas
            // origin and balance every successful BeginDraw, including errors.
            let result = buffer.cast::<ID3D11Texture2D>().map(|texture| {
                let area = D3D11_BOX {
                    left: offset.x as u32,
                    top: offset.y as u32,
                    front: 0,
                    right: offset.x as u32 + width,
                    bottom: offset.y as u32 + height,
                    back: 1,
                };
                self.context.UpdateSubresource(
                    &texture,
                    0,
                    Some(&area),
                    sprite.pixels.as_ptr().cast(),
                    stride,
                    0,
                );
            });
            drop(buffer);
            surface.EndDraw()?;
            result?;
            Ok(surface)
        }
    }
}
