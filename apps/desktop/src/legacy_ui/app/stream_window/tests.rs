use super::{Campfire, viewport_id};
use crate::{
    app::load_settings,
    media::video::{DecodedVideoFrame, Player, VideoDecoder, VideoEncoder},
    ui::window_preferences::WindowPreferences,
};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use moq_video::{Frame, I420, Size, Surface};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use winit::platform::windows::EventLoopBuilderExtWindows;

const PEER: &str = "synthetic-stream";

#[test]
#[ignore = "Native isolated two-window fixture with synthetic 4K H.264; requires a compatible GPU"]
fn detached_stream_window_ui_fixture() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::initialize()?;
    let settings = load_settings(&paths.settings)?;
    let preferences = WindowPreferences::load(&paths.settings)?;
    let [first_frame, second_frame] = synthetic_frames()?;
    let result = Arc::new(Mutex::new(None));
    let report = result.clone();
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([320.0, 180.0])
            .with_active(false),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire — проверка окна трансляции",
        options,
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, settings, preferences);
            let first_frame_id = first_frame.frame_id();
            let decoder = app.playback.watch(PEER.into(), Player::new);
            app.video_presentation.watch(PEER.into(), decoder);
            decoder.queue_fixture_frame(first_frame);
            app.open_stream_window(&creation.egui_ctx, PEER.into())?;
            Ok(Box::new(WindowFixture {
                app,
                stage: Stage::FirstFrame(first_frame_id),
                second_frame,
                started: Instant::now(),
                report,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Native fixture: {error}"))?;
    result
        .lock()
        .unwrap()
        .take()
        .context("The detached window check did not finish")?
}

#[derive(Debug)]
enum Stage {
    FirstFrame(u64),
    ChildMinimized,
    ChildRestored,
    RootMinimized,
    SecondFrame,
    Closed,
}

struct WindowFixture {
    app: Campfire,
    stage: Stage,
    second_frame: Arc<DecodedVideoFrame>,
    started: Instant,
    report: Arc<Mutex<Option<Result<()>>>>,
}

impl WindowFixture {
    fn advance(&mut self, context: &egui::Context) -> Result<bool> {
        let id = viewport_id();
        let (root_minimized, child) = context.input(|input| {
            (
                input.viewport().minimized == Some(true),
                input
                    .raw
                    .viewports
                    .get(&id)
                    .map(|viewport| viewport.minimized),
            )
        });
        match self.stage {
            Stage::FirstFrame(frame_id)
                if child.is_some()
                    && self.app.video_presentation.presented_on_gpu(PEER, frame_id) =>
            {
                context.send_viewport_cmd_to(id, egui::ViewportCommand::Minimized(true));
                self.stage = Stage::ChildMinimized;
            }
            Stage::ChildMinimized if child == Some(Some(true)) => {
                self.app.open_stream_window(context, PEER.into())?;
                self.stage = Stage::ChildRestored;
            }
            Stage::ChildRestored if child == Some(Some(false)) => {
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                self.stage = Stage::RootMinimized;
            }
            Stage::RootMinimized if root_minimized => {
                self.app
                    .playback
                    .source(PEER)
                    .context("The fixture stream stopped before presenting the second frame")?
                    .queue_fixture_frame(self.second_frame.clone());
                self.stage = Stage::SecondFrame;
            }
            Stage::SecondFrame
                if root_minimized
                    && self
                        .app
                        .video_presentation
                        .presented_on_gpu(PEER, self.second_frame.frame_id()) =>
            {
                context.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                context.send_viewport_cmd_to(id, egui::ViewportCommand::Close);
                self.stage = Stage::Closed;
            }
            Stage::Closed if !self.app.is_stream_in_window(PEER) && child.is_none() => {
                ensure!(
                    self.app.playback.is_watching(PEER),
                    "Closing the window stopped playback"
                );
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}

impl eframe::App for WindowFixture {
    fn logic(&mut self, context: &egui::Context, _: &mut eframe::Frame) {
        self.app.poll_video_playback(context);
        if self.started.elapsed() >= Duration::from_secs(12) {
            self.report.lock().unwrap().get_or_insert_with(|| {
                Err(anyhow::anyhow!(
                    "Timed out in detached window stage {:?}",
                    self.stage
                ))
            });
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, interface: &mut egui::Ui, _: &mut eframe::Frame) {
        let context = interface.ctx();
        self.app.draw_stream_window(context);
        match self.advance(context) {
            Ok(false) => context.request_repaint_after(Duration::from_millis(25)),
            result => {
                *self.report.lock().unwrap() = Some(result.map(|_| ()));
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn on_exit(&mut self, graphics_context: Option<&eframe::glow::Context>) {
        self.app.on_exit(graphics_context);
    }
}

fn synthetic_frames() -> Result<[Arc<DecodedVideoFrame>; 2]> {
    let size = Size::new(3840, 2160);
    let mut encoder = VideoEncoder::new(size.width, size.height, 60, 24_000_000)?;
    let mut decoder = VideoDecoder::new();
    let mut frames = Vec::new();
    for (index, luma) in [80, 168].into_iter().enumerate() {
        let mut pixels = vec![128; I420::len(size)?];
        pixels[..(size.width * size.height) as usize].fill(luma);
        let frame = Frame::new(
            Surface::I420(I420::new(size, pixels)?),
            moq_net::Timestamp::from_micros(index as u64 * 16_667)?,
        );
        for packet in encoder.encode(&frame)? {
            frames.extend(decoder.decode(packet)?);
        }
    }
    for packet in encoder.flush()? {
        frames.extend(decoder.decode(packet)?);
    }
    frames
        .try_into()
        .map_err(|frames: Vec<_>| anyhow::anyhow!("Expected two frames, got {}", frames.len()))
}
