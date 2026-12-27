use super::{
    screen::{CaptureServer, ShareQuality},
    video::{DecodedVideoFrame, Picture, VideoDecoder},
};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use campfire_application::screen_share::{CaptureError, CaptureFailure};
use campfire_networking::video_wire::VideoEgressFeedback;
use moq_video::{Color, I420, Size, Surface};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    sync::{Arc, atomic::AtomicBool},
};

pub(crate) mod channel;
mod process;
#[cfg(windows)]
mod texture;
mod watchdog;
pub(crate) use process::Client;
pub use process::Control;
#[cfg(windows)]
use std::sync::atomic::Ordering;
#[cfg(windows)]
pub use texture::NativePicture;
#[cfg(windows)]
pub(crate) use texture::OwnedPicture;
#[cfg(windows)]
pub use texture::PresentationDevices;

#[derive(Serialize, Deserialize)]
pub(crate) enum CaptureSource {
    Display(Option<String>),
    Window(String),
}
#[derive(Serialize, Deserialize)]
pub(crate) enum Command {
    Capture {
        source: CaptureSource,
        quality: ShareQuality,
        feedback: VideoEgressFeedback,
    },
    Next(VideoEgressFeedback),
    CapturePreview(CaptureSource),
    DecodePreview,
    ProbeHevc,
    Decode {
        software_h264: bool,
        wait_for_keyframe: bool,
        #[cfg(windows)]
        cpu: bool,
    },
    #[cfg(windows)]
    Readback,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct CaptureStatus {
    pub capture_fps: u64,
    pub stages: campfire_application::media_statistics::SourceStages,
    pub width: u64,
    pub height: u64,
    pub bitrate: u64,
    pub fixed_rate: bool,
    pub backend: Option<String>,
}
#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TextureInfo {
    id: u128,
    width: u32,
    height: u32,
    adapter_low: u32,
    adapter_high: i32,
}
#[derive(Serialize, Deserialize)]
pub(crate) enum Image {
    #[cfg(windows)]
    Native(TextureInfo),
    Planes {
        width: u32,
        height: u32,
    },
}
#[derive(Serialize, Deserialize)]
pub(crate) enum Reply {
    Ready,
    HevcSupport(bool),
    Preview {
        width: u32,
        height: u32,
    },
    Video(CaptureStatus),
    Picture {
        image: Option<Image>,
        timing: Option<(u64, u64)>,
        color: Option<u8>,
        frames: usize,
        skipped: u64,
    },
    Error {
        decoder_backend: bool,
        capture: Option<CaptureFailure>,
        detail: String,
    },
}

fn wire_color(color: Option<Color>) -> Option<u8> {
    Some(match color? {
        Color::Bt601Limited => 0,
        Color::Bt601Full => 1,
        Color::Bt709Limited => 2,
        Color::Bt709Full => 3,
        _ => return None,
    })
}
fn picture_color(color: Option<u8>) -> Option<Color> {
    match color {
        Some(0) => Some(Color::Bt601Limited),
        Some(1) => Some(Color::Bt601Full),
        Some(2) => Some(Color::Bt709Limited),
        Some(3) => Some(Color::Bt709Full),
        _ => None,
    }
}

pub const WORKER_ARGUMENT: &str = "--campfire-codec-worker";

#[cfg(windows)]
fn open_response_pipe(input: &mut impl Read) -> Result<File> {
    use std::os::windows::io::FromRawHandle;
    let mut raw = [0; size_of::<usize>()];
    input.read_exact(&mut raw)?;
    let handle = windows::Win32::Foundation::HANDLE(usize::from_le_bytes(raw) as _);
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    ensure!(
        !handle.is_invalid() && unsafe { GetFileType(handle) } == FILE_TYPE_PIPE,
        "Нет выходного канала"
    );
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

#[cfg(target_os = "linux")]
fn open_response_pipe(_input: &mut impl Read) -> Result<File> {
    use rustix::{
        fs::{FileType, fstat},
        io::{FdFlags, fcntl_setfd},
    };
    use std::os::fd::{BorrowedFd, FromRawFd};

    let descriptor: i32 = std::env::var("CAMPFIRE_CODEC_PIPE_FD")?.parse()?;
    ensure!(descriptor > 2, "Нет выходного канала");
    let borrowed = unsafe { BorrowedFd::borrow_raw(descriptor) };
    ensure!(
        FileType::from_raw_mode(fstat(borrowed)?.st_mode) == FileType::Fifo,
        "Выход кодека должен быть каналом"
    );
    fcntl_setfd(borrowed, FdFlags::CLOEXEC)?;
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

pub fn serve() -> Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = open_response_pipe(&mut input)?;
    // Do not tear down the platform between two hardware transforms, or
    // while the screen source is still shutting down on another thread.
    #[cfg(windows)]
    {
        moq_video::with_media_foundation(|| serve_requests(&mut input, &mut output))
    }
    #[cfg(not(windows))]
    serve_requests(&mut input, &mut output)
}

fn serve_requests(mut input: impl Read, mut output: impl Write) -> Result<()> {
    let mut capture = None;
    let mut decoder = VideoDecoder::new();
    #[cfg(windows)]
    let mut export = None;
    #[cfg(windows)]
    let mut last_frame = None;
    loop {
        let Some((request, data)) = channel::receive_next(&mut input)? else {
            return Ok(());
        };
        let result = (|| -> Result<(Reply, Bytes)> {
            match request {
                Command::ProbeHevc => {
                    let supported = VideoDecoder::new()
                        .preview_frame(Bytes::from_static(include_bytes!("video/hevc-probe.cfv")))
                        .is_ok();
                    Ok((Reply::HevcSupport(supported), Bytes::new()))
                }
                Command::Capture {
                    source,
                    quality,
                    feedback,
                } => {
                    ensure!(capture.is_none() && data.is_empty());
                    capture = Some(CaptureServer::new(source, quality, feedback)?);
                    Ok((Reply::Ready, Bytes::new()))
                }
                Command::Next(feedback) => capture
                    .as_mut()
                    .context("Захват не запущен")?
                    .next(feedback),
                Command::CapturePreview(source) => {
                    ensure!(capture.is_none() && data.is_empty());
                    let preview = super::screen::preview::capture_in_worker(source)?;
                    Ok((
                        Reply::Preview {
                            width: preview.width,
                            height: preview.height,
                        },
                        preview.rgba.into(),
                    ))
                }
                Command::DecodePreview => {
                    let frame = decoder.preview_frame(data.into())?;
                    let preview = super::screen::current_frame_preview(frame)?;
                    Ok((
                        Reply::Preview {
                            width: preview.width(),
                            height: preview.height(),
                        },
                        preview.into_data().into(),
                    ))
                }
                Command::Decode {
                    software_h264,
                    wait_for_keyframe,
                    #[cfg(windows)]
                    cpu,
                } => {
                    decoder.prefer_software_h264(software_h264);
                    if wait_for_keyframe {
                        decoder.wait_for_keyframe();
                    }
                    let before = decoder.skipped_packet_count();
                    let frames = decoder.decode_packet(data.into(), None)?;
                    let count = frames.len();
                    let skipped = decoder.skipped_packet_count().saturating_sub(before);
                    let decoded_frame = frames.into_iter().last();
                    #[cfg(windows)]
                    let decoded_frame = {
                        last_frame = decoded_frame;
                        &last_frame
                    };
                    let mut bytes = Bytes::new();
                    let mut image = None;
                    let timing = decoded_frame.as_ref().map(|f| (f.session, f.timestamp_us));
                    let color = decoded_frame
                        .as_ref()
                        .and_then(|f| wire_color(f.surface.color()));
                    if let Some(frame) = &decoded_frame {
                        #[cfg(windows)]
                        if !cpu
                            && let Picture::Local(Surface::Texture(surface)) = &frame.surface
                            && let Ok(info) = texture::Export::publish(&mut export, surface)
                        {
                            return Ok((
                                Reply::Picture {
                                    image: Some(Image::Native(info)),
                                    timing,
                                    color,
                                    frames: count,
                                    skipped,
                                },
                                bytes,
                            ));
                        }
                        #[cfg(windows)]
                        {
                            export = None;
                        }
                        let pixels = frame.surface.to_i420()?;
                        image = Some(Image::Planes {
                            width: pixels.width(),
                            height: pixels.height(),
                        });
                        bytes = Bytes::copy_from_slice(pixels.data());
                    }
                    Ok((
                        Reply::Picture {
                            image,
                            timing,
                            color,
                            frames: count,
                            skipped,
                        },
                        bytes,
                    ))
                }
                #[cfg(windows)]
                Command::Readback => {
                    export = None;
                    let frame = last_frame.as_ref().context("Нет готового кадра")?;
                    let pixels = frame.surface.to_i420()?;
                    Ok((
                        Reply::Picture {
                            image: Some(Image::Planes {
                                width: pixels.width(),
                                height: pixels.height(),
                            }),
                            timing: Some((frame.session, frame.timestamp_us)),
                            color: wire_color(frame.surface.color()),
                            frames: 1,
                            skipped: 0,
                        },
                        Bytes::copy_from_slice(pixels.data()),
                    ))
                }
            }
        })();
        match result {
            Ok((reply, data)) => channel::send(&mut output, &reply, &data)?,
            Err(error) => {
                channel::send(
                    &mut output,
                    &Reply::Error {
                        decoder_backend: error.is::<super::video::codec::DecoderBackendFailure>(),
                        capture: error
                            .downcast_ref::<CaptureError>()
                            .map(|error| error.cause),
                        detail: format!("{error:#}").chars().take(900).collect(),
                    },
                    &[],
                )?;
                return Err(error);
            }
        }
    }
}
pub struct RemoteDecoder {
    client: Client,
    #[cfg(windows)]
    import: Option<texture::Import>,
    #[cfg(windows)]
    presentation_devices: Arc<PresentationDevices>,
    cpu: Arc<AtomicBool>,
    software_h264: bool,
}
pub struct Output {
    pub frame: Option<Arc<DecodedVideoFrame>>,
    pub frames: usize,
    pub skipped: u64,
}
impl RemoteDecoder {
    pub fn start(
        control: &Control,
        #[cfg(windows)] presentation_devices: Arc<PresentationDevices>,
    ) -> Result<Self> {
        Ok(Self {
            client: Client::start(control)?,
            #[cfg(windows)]
            import: None,
            #[cfg(windows)]
            presentation_devices,
            cpu: Arc::default(),
            software_h264: false,
        })
    }
    pub(crate) fn prefer_software_h264(&mut self, software: bool) {
        self.software_h264 |= software;
    }
    pub fn decode(&mut self, packet: &[u8], wait_for_keyframe: bool) -> Result<Output> {
        let (reply, data) = self.client.call(
            &Command::Decode {
                software_h264: self.software_h264,
                wait_for_keyframe,
                #[cfg(windows)]
                cpu: self.cpu.load(Ordering::Relaxed),
            },
            packet,
        )?;
        let Reply::Picture {
            image,
            timing,
            color,
            frames,
            skipped,
        } = reply
        else {
            anyhow::bail!("Неверный ответ декодера")
        };
        let color = picture_color(color);
        let frame = match image {
            None => {
                ensure!(frames == 0 && data.is_empty());
                None
            }
            Some(image) => {
                let picture = match image {
                    Image::Planes { width, height } => planes(width, height, data, color)?,
                    #[cfg(windows)]
                    Image::Native(info) => match texture::Import::frame(
                        &mut self.import,
                        info,
                        &self.presentation_devices,
                    ) {
                        Ok(picture) => Picture::Imported(picture, color),
                        Err(_) => {
                            self.cpu.store(true, Ordering::Relaxed);
                            let (reply, data) = self.client.call(&Command::Readback, &[])?;
                            let Reply::Picture {
                                image: Some(Image::Planes { width, height }),
                                ..
                            } = reply
                            else {
                                anyhow::bail!("Нет резервного видеокадра")
                            };
                            planes(width, height, data, color)?
                        }
                    },
                };
                let (session, timestamp_us) =
                    timing.context("Нет времени декодированного кадра")?;
                Some(DecodedVideoFrame::picture(
                    picture,
                    self.cpu.clone(),
                    session,
                    timestamp_us,
                ))
            }
        };
        Ok(Output {
            frame,
            frames,
            skipped,
        })
    }
}
fn planes(width: u32, height: u32, bytes: Vec<u8>, color: Option<Color>) -> Result<Picture> {
    super::video::validate_dimensions(width, height)?;
    let pixels = I420::new(Size::new(width, height), bytes)?;
    Ok(Picture::Local(Surface::I420(if let Some(c) = color {
        pixels.with_color(c)
    } else {
        pixels
    })))
}
