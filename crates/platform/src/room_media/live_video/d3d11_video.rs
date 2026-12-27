//! GPU video conversion on the decoder's D3D11 device.

#[cfg(feature = "test-support")]
mod mask_fixture;
#[cfg(feature = "test-support")]
pub(super) use mask_fixture::verify_mask_pixels;

use anyhow::{Context, Result};
use campfire_media::NativePicture;
use moq_video::{Color, Size};
use std::{
    mem::ManuallyDrop,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, RECT, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice2},
        },
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::Interface,
};

pub(super) struct VideoTarget {
    texture: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
}

/// Converts one frame at a time. The presenter owns the target textures and
/// waits for completion before reusing the converter's completion event.
pub(super) struct VideoProcessor {
    size: Size,
    device: ID3D11Device,
    video_device: ID3D11VideoDevice,
    dxgi_device: IDXGIDevice2,
    video_context: ID3D11VideoContext1,
    formats: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    mask: MaskWriter,
    completion: OwnedHandle,
}

impl VideoProcessor {
    pub(super) fn new(source: &dyn NativePicture) -> Result<Self> {
        let size = Size::new(source.width(), source.height());
        let device = source.device().clone();
        let video_device = device.cast::<ID3D11VideoDevice>()?;
        let device_context = unsafe { device.GetImmediateContext()? };
        let video_context = device_context.cast::<ID3D11VideoContext1>()?;
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputWidth: size.width,
            InputHeight: size.height,
            OutputWidth: size.width,
            OutputHeight: size.height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            ..Default::default()
        };
        let formats = unsafe { video_device.CreateVideoProcessorEnumerator(&content)? };
        let processor = unsafe { video_device.CreateVideoProcessor(&formats, 0)? };
        unsafe {
            video_context.VideoProcessorSetOutputAlphaFillMode(
                &processor,
                D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE_OPAQUE,
                0,
            );
            video_context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
        }
        let mask = MaskWriter::new(&device, &device_context)?;
        let dxgi_device = device.cast()?;
        let event = unsafe { CreateEventW(None, false, false, None)? };
        let completion = unsafe { OwnedHandle::from_raw_handle(event.0) };
        Ok(Self {
            size,
            device,
            video_device,
            dxgi_device,
            video_context,
            formats,
            processor,
            mask,
            completion,
        })
    }

    pub(super) fn matches(&self, source: &dyn NativePicture) -> bool {
        self.size == Size::new(source.width(), source.height()) && self.device == *source.device()
    }

    /// Create the output view for a GPU texture supplied by the presenter.
    pub(super) fn output(&self, texture: ID3D11Texture2D) -> Result<VideoTarget> {
        let description = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        unsafe {
            self.video_device.CreateVideoProcessorOutputView(
                &texture,
                &self.formats,
                &description,
                Some(&mut view),
            )?;
        }
        Ok(VideoTarget {
            texture,
            view: view.context("D3D11 did not create the video output view")?,
        })
    }

    pub(super) fn submit(
        &self,
        source: &dyn NativePicture,
        color: Color,
        target: &VideoTarget,
        cutouts: &[RECT],
    ) -> Result<ID3D11VideoProcessorInputView> {
        let input_color = match color {
            Color::Bt601Full => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
            Color::Bt601Limited => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
            Color::Bt709Full => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
            _ => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
        };
        let mut input_view = None;
        let description = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        unsafe {
            self.video_device
                .CreateVideoProcessorInputView(
                    source.texture(),
                    &self.formats,
                    &description,
                    Some(&mut input_view),
                )
                .context("Opening decoded NV12 as a video processor input")?;
            let input_view = input_view.context("D3D11 did not create the video input view")?;
            self.video_context
                .VideoProcessorSetStreamColorSpace1(&self.processor, 0, input_color);
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(input_view.clone())),
                ..Default::default()
            };
            let result = self.video_context.VideoProcessorBlt(
                &self.processor,
                &target.view,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result.context("Converting the D3D11 video texture")?;
            self.submit_mask(target, cutouts)?;
            Ok(input_view)
        }
    }

    pub(super) fn submit_mask(&self, target: &VideoTarget, cutouts: &[RECT]) -> Result<()> {
        self.mask.apply(target, cutouts);
        unsafe {
            self.dxgi_device
                .EnqueueSetEvent(HANDLE(self.completion.as_raw_handle()))?;
        }
        Ok(())
    }

    /// Only the presentation worker waits here, never the window thread.
    pub(super) fn wait_for_completion(&self) -> Result<bool> {
        match unsafe { WaitForSingleObject(HANDLE(self.completion.as_raw_handle()), 16) } {
            WAIT_OBJECT_0 => {
                unsafe { self.device.GetDeviceRemovedReason()? };
                Ok(true)
            }
            WAIT_TIMEOUT => Ok(false),
            _ => Err(windows::core::Error::from_thread().into()),
        }
    }
}

// The entire video is one premultiplied surface. BGRA (0,0,0,0) exposes
// Iced beneath a control. All other pixels remain opaque. ClearView with a
// null rectangle list means "clear everything", so empty masks are skipped.
enum MaskWriter {
    Clear(ID3D11DeviceContext1),
    Copy {
        context: ID3D11DeviceContext,
        transparent: ID3D11Texture2D,
    },
}

impl MaskWriter {
    const PATCH: u32 = 256;

    fn new(device: &ID3D11Device, context: &ID3D11DeviceContext) -> Result<Self> {
        let mut options = D3D11_FEATURE_DATA_D3D11_OPTIONS::default();
        let supported = unsafe {
            device.CheckFeatureSupport(
                D3D11_FEATURE_D3D11_OPTIONS,
                std::ptr::from_mut(&mut options).cast(),
                size_of_val(&options) as u32,
            )
        };
        if supported.is_ok() && options.ClearView.as_bool() {
            return Ok(Self::Clear(context.cast()?));
        }
        Self::copy_fallback(device, context)
    }

    // Some 11.0 drivers don't implement rectangle clears. A single reusable
    // transparent patch keeps these GPUs on the same hardware playback path.
    fn copy_fallback(device: &ID3D11Device, context: &ID3D11DeviceContext) -> Result<Self> {
        let description = D3D11_TEXTURE2D_DESC {
            Width: Self::PATCH,
            Height: Self::PATCH,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let zeros = vec![0_u8; (Self::PATCH * Self::PATCH * 4) as usize];
        let initial = D3D11_SUBRESOURCE_DATA {
            pSysMem: zeros.as_ptr().cast(),
            SysMemPitch: Self::PATCH * 4,
            ..Default::default()
        };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&description, Some(&initial), Some(&mut texture))? };
        Ok(Self::Copy {
            context: context.clone(),
            transparent: texture.context("Creating a transparent video mask")?,
        })
    }

    fn apply(&self, target: &VideoTarget, cutouts: &[RECT]) {
        if cutouts.is_empty() {
            return;
        }
        match self {
            Self::Clear(context) => unsafe {
                context.ClearView(&target.view, &[0.; 4], Some(cutouts));
            },
            Self::Copy {
                context,
                transparent,
            } => {
                for area in cutouts {
                    let right = area.right as u32;
                    let bottom = area.bottom as u32;
                    for top in (area.top as u32..bottom).step_by(Self::PATCH as usize) {
                        for left in (area.left as u32..right).step_by(Self::PATCH as usize) {
                            let patch = D3D11_BOX {
                                right: Self::PATCH.min(right - left),
                                bottom: Self::PATCH.min(bottom - top),
                                back: 1,
                                ..Default::default()
                            };
                            unsafe {
                                context.CopySubresourceRegion(
                                    &target.texture,
                                    0,
                                    left,
                                    top,
                                    0,
                                    transparent,
                                    0,
                                    Some(&patch),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
