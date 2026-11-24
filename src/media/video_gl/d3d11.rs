use crate::media::codec_process::NativePicture;
use anyhow::{Context, Result, ensure};
use eframe::glow::{self, HasContext};
use moq_video::{Color, Size};
use std::{
    ffi::{CStr, c_char, c_void},
    mem::ManuallyDrop,
    num::NonZeroUsize,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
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

pub(super) struct NativePresenter {
    images: [SharedImage; 2],
    processor: VideoProcessor,
    displayed: Option<(usize, u64)>,
    pending: Option<PendingFrame>,
    #[cfg(test)]
    defer_completion_until: Option<Instant>,
}

struct PendingFrame {
    image: usize,
    frame_id: u64,
    submitted: Instant,
    _input: ID3D11VideoProcessorInputView,
}

impl NativePresenter {
    #[cfg(test)]
    pub(super) fn presents(&self, frame_id: u64) -> bool {
        self.displayed.is_some_and(|(_, id)| id == frame_id)
    }

    #[cfg(test)]
    pub(super) fn defer_completion(&mut self, duration: Duration) {
        self.defer_completion_until = Some(Instant::now() + duration);
    }

    pub(super) fn new(gl: &glow::Context, source: &dyn NativePicture) -> Result<Self> {
        let functions = InteropFunctions::load()?;
        let processor = VideoProcessor::new(source).context("Preparing D3D11 video processor")?;
        let register = |index: usize| {
            SharedImage::new(
                gl,
                functions,
                &processor.device,
                &processor.targets[index].texture,
            )
        };
        let front = register(0)?;
        let back = match register(1) {
            Ok(image) => image,
            Err(error) => {
                front.destroy(gl);
                return Err(error);
            }
        };
        Ok(Self {
            images: [front, back],
            processor,
            displayed: None,
            pending: None,
            #[cfg(test)]
            defer_completion_until: None,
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
    ) -> Result<super::PaintOutcome> {
        if let Some(pending) = &self.pending {
            #[cfg(not(test))]
            let poll = true;
            #[cfg(test)]
            let poll = self
                .defer_completion_until
                .is_none_or(|until| Instant::now() >= until);
            let completed = poll && self.processor.completed()?;
            if completed {
                self.displayed = Some((pending.image, pending.frame_id));
                self.pending = None;
            } else {
                ensure!(
                    pending.submitted.elapsed() < Duration::from_secs(1),
                    "GPU не завершил подготовку видеокадра за 1 с"
                );
            }
        }
        if let Some((image, _)) = self.displayed {
            self.images[image].with_texture(paint)?;
        }
        // Draw the completed image before queuing another GPU conversion. The
        // conversion only writes to the other texture, which GL is not reading.
        if self.pending.is_none() && self.displayed.is_none_or(|(_, id)| id < frame_id) {
            let image = self.displayed.map_or(0, |(image, _)| 1 - image);
            let input = self.processor.submit(source, color, image)?;
            self.pending = Some(PendingFrame {
                image,
                frame_id,
                submitted: Instant::now(),
                _input: input,
            });
        }
        Ok(super::PaintOutcome {
            frame_id: self.displayed.map(|(_, id)| id),
            pending: self.pending.is_some(),
        })
    }

    pub(super) fn destroy(self, gl: &glow::Context) {
        for image in self.images {
            image.destroy(gl);
        }
    }
}

struct VideoTarget {
    texture: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
}

struct VideoProcessor {
    size: Size,
    device: ID3D11Device,
    video_device: ID3D11VideoDevice,
    dxgi_device: IDXGIDevice2,
    video_context: ID3D11VideoContext1,
    formats: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    targets: [VideoTarget; 2],
    completion: OwnedHandle,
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
            MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
            ..Default::default()
        };
        let view_description = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let create_target = || -> Result<VideoTarget> {
            let mut texture = None;
            unsafe { device.CreateTexture2D(&description, None, Some(&mut texture))? };
            let texture = texture.context("D3D11 did not allocate the video texture")?;
            let mut view = None;
            unsafe {
                video_device.CreateVideoProcessorOutputView(
                    &texture,
                    &formats,
                    &view_description,
                    Some(&mut view),
                )?;
            }
            Ok(VideoTarget {
                texture,
                view: view.context("D3D11 did not create the video output view")?,
            })
        };
        let targets = [create_target()?, create_target()?];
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
            targets,
            completion,
        })
    }

    fn submit(
        &self,
        source: &dyn NativePicture,
        color: Color,
        target: usize,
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
                &self.targets[target].view,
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

    fn completed(&self) -> Result<bool> {
        // A zero timeout only checks the signal. It never waits on the GPU.
        match unsafe { WaitForSingleObject(HANDLE(self.completion.as_raw_handle()), 0) } {
            WAIT_OBJECT_0 => {
                unsafe { self.device.GetDeviceRemovedReason()? };
                Ok(true)
            }
            WAIT_TIMEOUT => Ok(false),
            _ => Err(windows::core::Error::from_thread().into()),
        }
    }
}

type Handle = *mut c_void;
type LockObjects = unsafe extern "system" fn(Handle, i32, *mut Handle) -> i32;

#[derive(Clone, Copy)]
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
