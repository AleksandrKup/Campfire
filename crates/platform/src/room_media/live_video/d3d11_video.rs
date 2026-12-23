//! GPU video conversion on the decoder's D3D11 device.

use anyhow::{Context, Result};
use campfire_media::NativePicture;
use moq_video::{Color, Size};
use std::{
    mem::ManuallyDrop,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice2},
        },
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::Interface,
};

pub(super) struct VideoTarget {
    _texture: ID3D11Texture2D,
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
            video_context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
        }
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
            _texture: texture,
            view: view.context("D3D11 did not create the video output view")?,
        })
    }

    pub(super) fn submit(
        &self,
        source: &dyn NativePicture,
        color: Color,
        target: &VideoTarget,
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
            self.dxgi_device
                .EnqueueSetEvent(HANDLE(self.completion.as_raw_handle()))?;
            Ok(input_view)
        }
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
