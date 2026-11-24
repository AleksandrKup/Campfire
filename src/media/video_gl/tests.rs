mod client_stream;
use super::{HasContext, I420, Resources, Surface, egui, glow};
use crate::media::video::{DecodedVideoFrame, VideoDecoder, VideoEncoder};
use anyhow::{Context, Result, ensure};
use moq_video::{Frame, Size};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use winit::platform::windows::EventLoopBuilderExtWindows;

#[test]
#[ignore = "Requires a GPU with Windows hardware H.264 and Direct3D/OpenGL texture sharing"]
fn native_4k_video_presentation() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let timing =
        super::timing_fixture::start(&crate::storage::DataPaths::initialize()?, Instant::now())?;
    let result = Arc::new(Mutex::new(None));
    let report = result.clone();
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_visible(false)
            .with_inner_size([64.0, 64.0]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire — аппаратный вывод тестового кадра",
        options,
        Box::new(move |creation| {
            let checked = creation
                .gl
                .as_ref()
                .context("No OpenGL context")
                .and_then(|gl| {
                    verify_failed_texture_allocation(gl)?;
                    verify_native_presentation(gl)
                });
            *report.lock().unwrap() = Some(checked);
            Ok(Box::new(HiddenFixture))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Native fixture: {error}"))?;
    let presentation_check = result
        .lock()
        .unwrap()
        .take()
        .context("Native presentation check did not run")?;
    if let Some(timing) = timing {
        timing.finish()?;
    }
    presentation_check
}

struct HiddenFixture;

fn verify_failed_texture_allocation(gl: &glow::Context) -> Result<()> {
    let mut allocated = Vec::new();
    let previous = unsafe { gl.get_parameter_texture(glow::TEXTURE_BINDING_2D) };
    let result = Resources::with_texture_allocator(gl, || unsafe {
        if allocated.len() == 2 {
            return Err("synthetic third texture allocation failure".into());
        }
        let texture = gl.create_texture()?;
        // A generated GL name becomes a texture object on first bind.
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        allocated.push(texture);
        Ok(texture)
    });
    unsafe { gl.bind_texture(glow::TEXTURE_2D, previous) };
    ensure!(
        result.err().as_deref() == Some("synthetic third texture allocation failure"),
        "The fixture did not reach the third texture allocation"
    );
    ensure!(
        allocated
            .into_iter()
            .all(|texture| !unsafe { gl.is_texture(texture) }),
        "A failed renderer retained a plane texture"
    );
    Ok(())
}

impl eframe::App for HiddenFixture {
    fn ui(&mut self, interface: &mut egui::Ui, _: &mut eframe::Frame) {
        interface
            .ctx()
            .send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

pub(super) fn verify_native_presentation(gl: &glow::Context) -> Result<()> {
    let size = Size::new(3840, 2160);
    thread::scope(|workers| {
        let (sender, receiver) = mpsc::sync_channel(1);
        let decoder = workers.spawn(move || produce_test_frames(size, sender));
        let rendered = present_test_frames(gl, size, receiver);
        let decoded = decoder
            .join()
            .map_err(|_| anyhow::anyhow!("The test decoder thread panicked"))?;
        decoded?;
        rendered
    })
}

fn gray_test_frame(size: Size, top: u8, bottom: u8) -> Result<Frame> {
    let mut pixels = vec![128; I420::len(size)?];
    let luma_count = (size.width * size.height) as usize;
    pixels[..luma_count / 2].fill(top);
    pixels[luma_count / 2..luma_count].fill(bottom);
    Ok(Frame::new(
        Surface::I420(I420::new(size, pixels)?),
        moq_net::Timestamp::ZERO,
    ))
}

fn produce_test_frames(size: Size, sender: mpsc::SyncSender<Arc<DecodedVideoFrame>>) -> Result<()> {
    let mut dark_top = gray_test_frame(size, 80, 168)?;
    let mut light_top = gray_test_frame(size, 168, 80)?;
    let mut encoder = VideoEncoder::new(size.width, size.height, 60, 24_000_000)?;
    let mut decoder = VideoDecoder::new();
    let mut decode_packets = |packets| -> Result<bool> {
        for packet in packets {
            for decoded in decoder.decode(packet)? {
                if sender.send(decoded).is_err() {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    };
    for frame_index in 0..60 {
        let input = if frame_index < 30 {
            &mut dark_top
        } else {
            &mut light_top
        };
        input.timestamp = moq_net::Timestamp::from_micros(frame_index * 1_000_000 / 60)?;
        if !decode_packets(encoder.encode(input)?)? {
            return Ok(());
        }
    }
    decode_packets(encoder.flush()?)?;
    Ok(())
}

fn present_test_frames(
    gl: &glow::Context,
    size: Size,
    frames: mpsc::Receiver<Arc<DecodedVideoFrame>>,
) -> Result<()> {
    let width = size.width as i32;
    let height = size.height as i32;
    let mut renderer = Resources::new(gl).map_err(anyhow::Error::msg)?;
    let framebuffer = unsafe { gl.create_framebuffer() }.map_err(anyhow::Error::msg)?;
    let render_target = unsafe { gl.create_texture() }.map_err(anyhow::Error::msg)?;
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(render_target));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            width,
            height,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(render_target),
            0,
        );
        ensure!(
            gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE,
            "The test framebuffer is incomplete"
        );
        gl.disable(glow::SCISSOR_TEST);
        gl.viewport(0, 0, width, height);
        gl.clear_color(1.0, 0.0, 1.0, 1.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
    }
    let mut presented_frames = 0;
    let mut presentation_time = Duration::ZERO;
    let mut last_frame: Option<Arc<DecodedVideoFrame>> = None;
    for decoded in frames {
        ensure!(
            decoded.size() == size && decoded.surface.native().is_some(),
            "Expected a 4K D3D11 surface from the decoder"
        );
        if presented_frames == 1 {
            let previous_id = last_frame.as_ref().unwrap().id;
            let status = renderer.paint(gl, &decoded);
            ensure!(status.pending && status.frame_id == Some(previous_id));
            renderer
                .native
                .as_mut()
                .unwrap()
                .defer_completion(Duration::from_millis(40));
            let status = renderer.paint(gl, &decoded);
            ensure!(
                status.pending && status.frame_id == Some(previous_id),
                "A pending conversion displaced the last completed image"
            );
            let pixel = read_pixel(gl, width / 2, height * 3 / 4);
            ensure!(
                pixel[0].abs_diff(75) < 8,
                "The completed image was not redrawn"
            );
        }
        let started = Instant::now();
        loop {
            let status = renderer.paint(gl, &decoded);
            if status.frame_id == Some(decoded.id) {
                break;
            }
            ensure!(
                status.pending && started.elapsed() < Duration::from_secs(2),
                "GPU presentation did not finish"
            );
            thread::sleep(Duration::from_millis(1));
        }
        unsafe { gl.finish() };
        if presented_frames > 0 {
            presentation_time += started.elapsed();
        } else {
            let top = read_pixel(gl, width / 2, height * 3 / 4);
            if top[0].abs_diff(75) >= 8 {
                // Read only our synthetic frame. A blocking download helps diagnose
                // whether the source is black or cross-API submission is delayed.
                let pixels = decoded.surface.to_i420()?;
                let column = size.width as usize / 2;
                let source_top =
                    pixels.y()[size.width as usize * (size.height as usize / 4) + column];
                let source_bottom =
                    pixels.y()[size.width as usize * (size.height as usize * 3 / 4) + column];
                renderer.paint(gl, &decoded);
                unsafe { gl.finish() };
                let after_download = read_pixel(gl, width / 2, height * 3 / 4);
                anyhow::bail!(
                    "First frame was not drawn correctly: {top:?}; source luma top={source_top}, bottom={source_bottom}; after diagnostic download={after_download:?}; native={}",
                    renderer.native.is_some()
                );
            }
        }
        presented_frames += 1;
        ensure!(
            renderer.native.is_some(),
            "Rendering fell back to system-memory pixels"
        );
        last_frame = Some(decoded);
    }
    ensure!(
        presented_frames >= 55,
        "Only {presented_frames} rendered frames"
    );
    let top = read_pixel(gl, width / 2, height * 3 / 4);
    let bottom = read_pixel(gl, width / 2, height / 4);
    ensure!(
        top[0].abs_diff(177) < 8 && bottom[0].abs_diff(75) < 8,
        "Unexpected GPU colors or picture orientation. Top {top:?}, bottom {bottom:?}"
    );

    let mut fallback = Resources::new(gl).map_err(anyhow::Error::msg)?;
    fallback.use_native = false;
    let last_frame = last_frame.context("The decoder returned no frames")?;
    ensure!(fallback.paint(gl, &last_frame).frame_id.is_none());
    // The decoder supplies an I420 frame on its worker after that request.
    let fallback_frame = DecodedVideoFrame::picture(
        crate::media::video::Picture::Local(Surface::I420(
            last_frame.surface.to_i420()?.into_owned(),
        )),
        Arc::default(),
        last_frame.session,
        last_frame.timestamp_us,
    );
    ensure!(fallback.paint(gl, &fallback_frame).frame_id == Some(fallback_frame.id));
    let fallback_top = read_pixel(gl, width / 2, height * 3 / 4);
    let fallback_bottom = read_pixel(gl, width / 2, height / 4);
    ensure!(
        fallback_top[0].abs_diff(top[0]) < 5 && fallback_bottom[0].abs_diff(bottom[0]) < 5,
        "Fallback colors disagree with GPU output"
    );

    eprintln!(
        "{presented_frames} synthetic 4K frames, mean GPU presentation incl. synchronization {:.2} ms",
        1000.0 * presentation_time.as_secs_f64() / (presented_frames - 1) as f64
    );
    fallback.destroy(gl);
    renderer.destroy(gl);
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.delete_texture(render_target);
        gl.delete_framebuffer(framebuffer);
        ensure!(gl.get_error() == glow::NO_ERROR, "OpenGL reported an error");
    }
    Ok(())
}

fn read_pixel(gl: &glow::Context, column: i32, row: i32) -> [u8; 4] {
    let mut pixel = [0; 4];
    unsafe {
        gl.read_pixels(
            column,
            row,
            1,
            1,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut pixel)),
        );
    }
    pixel
}
