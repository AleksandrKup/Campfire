use crate::media::codec_process::NativePicture;
use anyhow::{Context, Result, ensure};
use eframe::glow::{self, HasContext};
use moq_video::{Color, Size};
use std::{
    ffi::{CStr, c_char, c_void},
    mem::ManuallyDrop,
    num::NonZeroUsize,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::Interface,
};

pub(super) struct NativePresenter {
    image: SharedImage,
    processor: VideoProcessor,
    last_frame: u64,
}

impl NativePresenter {
    #[cfg(test)]
    pub(super) fn presents(&self, frame_id: u64) -> bool {
        self.last_frame == frame_id
    }

    pub(super) fn new(
        gl: &glow::Context,
        source: &dyn NativePicture,
        color: Color,
        frame_id: u64,
    ) -> Result<Self> {
        let functions = InteropFunctions::load()?;
        let processor = VideoProcessor::new(source).context("Preparing D3D11 video processor")?;
        processor.convert(source, color)?;
        let image = SharedImage::new(gl, functions, &processor.device, &processor.output)?;
        Ok(Self {
            image,
            processor,
            last_frame: frame_id,
        })
    }

    pub(super) fn matches(&self, source: &dyn NativePicture) -> bool {
        self.processor.size == Size::new(source.width(), source.height())
            && self.processor.device == *source.device()
    }

    pub(super) fn draw(
        &mut self,
        source: &dyn NativePicture,
        color: Color,
        frame_id: u64,
        paint: impl FnOnce(glow::Texture),
    ) -> Result<()> {
        if self.last_frame != frame_id {
            self.processor.convert(source, color)?;
            self.last_frame = frame_id;
        }
        self.image.with_texture(paint)
    }

    pub(super) fn destroy(self, gl: &glow::Context) {
        self.image.destroy(gl);
    }
}

struct VideoProcessor {
    size: Size,
    device: ID3D11Device,
    video_device: ID3D11VideoDevice,
    device_context: ID3D11DeviceContext,
    video_context: ID3D11VideoContext1,
    formats: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    output: ID3D11Texture2D,
    output_view: ID3D11VideoProcessorOutputView,
    completion: ID3D11Query,
}

impl VideoProcessor {
    fn new(source: &dyn NativePicture) -> Result<Self> {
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
        let description = D3D11_TEXTURE2D_DESC {
            Width: size.width,
            Height: size.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            // Keep subsequent video processor writes visible to the WGL reader.
            MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
            ..Default::default()
        };
        let mut output = None;
        unsafe { device.CreateTexture2D(&description, None, Some(&mut output))? };
        let output = output.context("D3D11 did not allocate the video texture")?;
        let mut output_view = None;
        let view_description = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        unsafe {
            video_device.CreateVideoProcessorOutputView(
                &output,
                &formats,
                &view_description,
                Some(&mut output_view),
            )?;
            video_context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
        }
        let mut completion = None;
        unsafe {
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut completion),
            )?;
        }
        Ok(Self {
            size,
            device,
            video_device,
            device_context,
            video_context,
            formats,
            processor,
            output,
            output_view: output_view.context("D3D11 did not create the video output view")?,
            completion: completion.context("D3D11 did not create a conversion completion query")?,
        })
    }

    fn convert(&self, source: &dyn NativePicture, color: Color) -> Result<()> {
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
            self.video_context
                .VideoProcessorSetStreamColorSpace1(&self.processor, 0, input_color);
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(
                    input_view.context("D3D11 did not create the video input view")?,
                )),
                ..Default::default()
            };
            let result = self.video_context.VideoProcessorBlt(
                &self.processor,
                &self.output_view,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result.context("Converting the D3D11 video texture")?;
            // Video processing can finish after WGL has accepted the resource.
            // Publish the write and confirm completion without downloading pixels.
            self.device_context.End(&self.completion);
            self.device_context.Flush();
        }
        self.wait_for_conversion()
    }

    fn wait_for_conversion(&self) -> Result<()> {
        let started = Instant::now();
        loop {
            let mut completed = 0u32;
            unsafe {
                self.device_context.GetData(
                    &self.completion,
                    Some((&mut completed as *mut u32).cast()),
                    std::mem::size_of::<u32>() as u32,
                    0,
                )?;
            }
            if completed != 0 {
                return Ok(());
            }
            ensure!(
                started.elapsed() < Duration::from_secs(1),
                "GPU не завершил подготовку видеокадра за 1 с"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

type Handle = *mut c_void;
type LockObjects = unsafe extern "system" fn(Handle, i32, *mut Handle) -> i32;

struct InteropFunctions {
    open: unsafe extern "system" fn(Handle) -> Handle,
    close: unsafe extern "system" fn(Handle) -> i32,
    register: unsafe extern "system" fn(Handle, Handle, u32, u32, u32) -> Handle,
    unregister: unsafe extern "system" fn(Handle, Handle) -> i32,
    lock: LockObjects,
    unlock: LockObjects,
}

#[link(name = "opengl32")]
unsafe extern "system" {
    fn wglGetProcAddress(name: *const c_char) -> *mut c_void;
}

fn entry_point(name: &CStr) -> Result<*mut c_void> {
    let address = unsafe { wglGetProcAddress(name.as_ptr()) };
    ensure!(
        !matches!(address as usize, 0 | 1 | 2 | 3 | usize::MAX),
        "Missing WGL entry point {}",
        name.to_string_lossy()
    );
    Ok(address)
}

impl InteropFunctions {
    fn load() -> Result<Self> {
        // These signatures come from WGL_NV_DX_interop. They are resolved in the
        // window's current OpenGL context and only called on that render thread.
        unsafe {
            Ok(Self {
                open: std::mem::transmute::<*mut c_void, unsafe extern "system" fn(Handle) -> Handle>(
                    entry_point(c"wglDXOpenDeviceNV")?,
                ),
                close: std::mem::transmute::<*mut c_void, unsafe extern "system" fn(Handle) -> i32>(
                    entry_point(c"wglDXCloseDeviceNV")?,
                ),
                register: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "system" fn(Handle, Handle, u32, u32, u32) -> Handle,
                >(entry_point(c"wglDXRegisterObjectNV")?),
                unregister: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "system" fn(Handle, Handle) -> i32,
                >(entry_point(c"wglDXUnregisterObjectNV")?),
                lock: std::mem::transmute::<*mut c_void, LockObjects>(entry_point(
                    c"wglDXLockObjectsNV",
                )?),
                unlock: std::mem::transmute::<*mut c_void, LockObjects>(entry_point(
                    c"wglDXUnlockObjectsNV",
                )?),
            })
        }
    }
}

struct SharedImage {
    functions: InteropFunctions,
    device: NonZeroUsize,
    object: NonZeroUsize,
    texture: glow::Texture,
}

impl SharedImage {
    fn new(
        gl: &glow::Context,
        functions: InteropFunctions,
        device: &ID3D11Device,
        source: &ID3D11Texture2D,
    ) -> Result<Self> {
        const ACCESS_READ_ONLY: u32 = 0;
        unsafe {
            let texture = gl.create_texture().map_err(anyhow::Error::msg)?;
            let handle = (functions.open)(device.as_raw());
            let Some(device) = NonZeroUsize::new(handle as usize) else {
                gl.delete_texture(texture);
                return Err(std::io::Error::last_os_error())
                    .context("Opening the D3D11 device in OpenGL");
            };
            let object = (functions.register)(
                handle,
                source.as_raw(),
                texture.0.get(),
                glow::TEXTURE_2D,
                ACCESS_READ_ONLY,
            );
            let Some(object) = NonZeroUsize::new(object as usize) else {
                let error = std::io::Error::last_os_error();
                (functions.close)(handle);
                gl.delete_texture(texture);
                return Err(error).context("Registering the D3D11 texture in OpenGL");
            };
            let image = Self {
                functions,
                device,
                object,
                texture,
            };
            if let Err(error) = image.with_texture(|texture| {
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MIN_FILTER,
                    glow::LINEAR as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MAG_FILTER,
                    glow::LINEAR as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_S,
                    glow::CLAMP_TO_EDGE as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_T,
                    glow::CLAMP_TO_EDGE as i32,
                );
                gl.bind_texture(glow::TEXTURE_2D, None);
            }) {
                image.destroy(gl);
                return Err(error);
            }
            Ok(image)
        }
    }

    fn with_texture(&self, paint: impl FnOnce(glow::Texture)) -> Result<()> {
        let device = self.device.get() as Handle;
        let mut object = self.object.get() as Handle;
        if unsafe { (self.functions.lock)(device, 1, &mut object) } == 0 {
            return Err(std::io::Error::last_os_error())
                .context("Acquiring the shared video texture");
        }
        let lock = TextureLock {
            device,
            object,
            unlock: self.functions.unlock,
        };
        paint(self.texture);
        lock.release()
    }

    fn destroy(self, gl: &glow::Context) {
        unsafe {
            let device = self.device.get() as Handle;
            (self.functions.unregister)(device, self.object.get() as Handle);
            gl.delete_texture(self.texture);
            (self.functions.close)(device);
        }
    }
}

struct TextureLock {
    device: Handle,
    object: Handle,
    unlock: LockObjects,
}

impl TextureLock {
    fn release(mut self) -> Result<()> {
        self.unlock()?;
        self.object = std::ptr::null_mut();
        Ok(())
    }

    fn unlock(&mut self) -> Result<()> {
        if unsafe { (self.unlock)(self.device, 1, &mut self.object) } == 0 {
            return Err(std::io::Error::last_os_error())
                .context("Releasing the shared video texture");
        }
        Ok(())
    }
}

impl Drop for TextureLock {
    fn drop(&mut self) {
        if !self.object.is_null() {
            let _ = self.unlock();
        }
    }
}
