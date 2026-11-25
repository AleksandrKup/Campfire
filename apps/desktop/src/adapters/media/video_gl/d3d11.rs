use crate::media::{
    codec_process::NativePicture,
    d3d11_video::{VideoProcessor, VideoTarget},
};
use anyhow::{Context, Result, ensure};
use eframe::glow::{self, HasContext};
use moq_video::Color;
use std::{
    ffi::{CStr, c_char, c_void},
    num::NonZeroUsize,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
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
        let prepare_target = || processor.output(shared_texture(source)?);
        let [front_target, back_target] = [
            prepare_target().context("Preparing the front D3D11 video target")?,
            prepare_target().context("Preparing the back D3D11 video target")?,
        ];
        let register = |target| SharedImage::new(gl, functions, source.device(), target);
        let front = register(front_target)?;
        let back = match register(back_target) {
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
        self.processor.matches(source)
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
            let input = self
                .processor
                .submit(source, color, &self.images[image].target)?;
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

fn shared_texture(source: &dyn NativePicture) -> Result<ID3D11Texture2D> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: source.width(),
        Height: source.height(),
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
    let mut texture = None;
    unsafe {
        source
            .device()
            .CreateTexture2D(&description, None, Some(&mut texture))?
    };
    texture.context("D3D11 did not allocate the video texture")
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
    target: VideoTarget,
}

impl SharedImage {
    fn new(
        gl: &glow::Context,
        functions: InteropFunctions,
        device: &ID3D11Device,
        target: VideoTarget,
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
                target.texture.as_raw(),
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
                target,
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
