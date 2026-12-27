use crate::media::codec_workers::{CodecTask, CodecWorkers};
use crate::media::video::{
    EncodedVideoPacket, StreamStatistics, VideoEncoder, validate_dimensions,
};
use anyhow::{Context, Result};
use bytes::Bytes;
use campfire_application::{
    capture_catalog::{SourceLabel, SourceList},
    screen_share::{CaptureError, CaptureFailure},
};
use campfire_networking::video_wire::VideoSendPressure;
use moq_video::Size;
use std::sync::{Arc, atomic::Ordering, mpsc};
use std::time::Instant;
use tokio::sync::{oneshot, watch};

pub(crate) mod bitrate;
pub mod catalog;
mod process;
pub(crate) mod progress;
pub(crate) use process::CaptureServer;
pub(crate) mod preview;
pub(crate) mod quality;
#[cfg(all(feature = "test-support", windows))]
pub(crate) mod source_end_fixture;
use bitrate::AdaptiveBitrate;
pub(super) use campfire_application::screen_share::ShareQuality;
use preview::PreviewCapture;
pub(super) use preview::current_frame_preview;

pub(super) use campfire_application::capture_catalog::ScreenSource as Source;

fn native_source(source: Source) -> moq_video::capture::Source {
    match source {
        Source::Display(id) => moq_video::capture::Source::Display(id),
        Source::Window(id) => moq_video::capture::Source::Window(id),
    }
}

fn supports_preview(_source: &Source) -> bool {
    #[cfg(target_os = "linux")]
    if matches!(_source, Source::Display(None)) && std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return false;
    }
    true
}

fn sources() -> Result<SourceList<Source>> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return Ok(vec![(SourceLabel::SystemPicker, Source::Display(None))]);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut result = vec![];
        for (index, display) in moq_video::capture::displays()
            .await?
            .into_iter()
            .enumerate()
        {
            result.push((
                SourceLabel::Display {
                    index: index + 1,
                    width: display.width,
                    height: display.height,
                },
                Source::Display(Some(display.id)),
            ));
        }
        for window in moq_video::capture::windows().await? {
            if !window.title.is_empty() {
                result.push((SourceLabel::Window(window.title), Source::Window(window.id)));
            }
        }
        Ok(result)
    })
}
pub struct Sharing {
    process: Option<crate::media::codec_process::Control>,
    stop: watch::Sender<bool>,
    task: Option<CodecTask<VideoEncoder>>,
    pub(super) errors: mpsc::Receiver<CaptureError>,
    pub(in crate::media) stats: Arc<StreamStatistics>,
    encoder_progress: Arc<progress::EncoderProgress>,
}

pub struct PendingSharing {
    sharing: Sharing,
    ready: oneshot::Receiver<()>,
    activate: oneshot::Sender<()>,
}

impl PendingSharing {
    pub fn ready(&mut self) -> Result<bool> {
        match self.ready.try_recv() {
            Ok(()) => Ok(true),
            Err(oneshot::error::TryRecvError::Empty) => Ok(false),
            Err(oneshot::error::TryRecvError::Closed) => match self.sharing.errors.try_recv() {
                Ok(error) => Err(error.into()),
                // The activation sender can drop as the worker unwinds, before
                // it publishes the capture error.
                Err(mpsc::TryRecvError::Empty) => Ok(false),
                Err(mpsc::TryRecvError::Disconnected) => Err(CaptureError {
                    cause: CaptureFailure::Source,
                    detail: "capture worker exited before activation".into(),
                }
                .into()),
            },
        }
    }

    pub fn activate(self) -> Sharing {
        let _ = self.activate.send(());
        self.sharing
    }
}

fn capture_failure(error: anyhow::Error) -> CaptureError {
    error
        .downcast::<CaptureError>()
        .unwrap_or_else(|error| CaptureError {
            cause: CaptureFailure::Source,
            detail: format!("{error:#}"),
        })
}

fn source_failure(error: moq_video::Error) -> CaptureError {
    CaptureError {
        cause: if matches!(error, moq_video::Error::PermissionDenied(_)) {
            CaptureFailure::PermissionDenied
        } else {
            CaptureFailure::Source
        },
        detail: error.to_string(),
    }
}

fn encoder_failure(error: anyhow::Error) -> CaptureError {
    CaptureError {
        cause: CaptureFailure::Encoder,
        detail: format!("{error:#}"),
    }
}

struct AwaitingActivation {
    ready: oneshot::Sender<()>,
    activate: oneshot::Receiver<()>,
}

impl AwaitingActivation {
    async fn wait(self, stopped: &mut watch::Receiver<bool>) -> bool {
        if self.ready.send(()).is_err() {
            return false;
        }
        tokio::select! {
            biased;
            _ = stopped.changed() => false,
            result = self.activate => result.is_ok(),
        }
    }
}

impl Sharing {
    pub fn statistics(&self) -> &dyn campfire_application::media_statistics::VideoStatistics {
        self.stats.as_ref()
    }

    fn prepare_local(
        source: Source,
        sender: tokio::sync::mpsc::Sender<Bytes>,
        quality: ShareQuality,
        send_pressure: Arc<VideoSendPressure>,
        workers: &Arc<CodecWorkers<VideoEncoder>>,
    ) -> PendingSharing {
        let (stop, mut stopped) = watch::channel(false);
        let (report_ready, ready) = oneshot::channel();
        let (activate, wait_for_activation) = oneshot::channel();
        let (error_sender, errors) = mpsc::channel();
        let stats = Arc::new(StreamStatistics::default());
        let counters = stats.clone();
        let encoder_progress = Arc::new(progress::EncoderProgress::default());
        let progress = encoder_progress.clone();
        let task = workers.start(move |idle| {
            let mut encoder: Option<VideoEncoder> = None;
            let result = (|| -> Result<()> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async {
                    let mut waiting = Some(AwaitingActivation {
                        ready: report_ready,
                        activate: wait_for_activation,
                    });
                    let mut config = moq_video::capture::Config::default();
                    config.source = native_source(source);
                    config.framerate = Some(moq_video::Rate::new(quality.frames_per_second, 1)?);
                    let mut adaptive = AdaptiveBitrate::new(
                        quality.minimum_bitrate_mbps,
                        quality.bitrate_limit_mbps,
                        Instant::now(),
                        send_pressure.feedback(),
                    );
                    let mut hevc_encoder_failed = false;
                    let mut keyframe_request = send_pressure.feedback().keyframe_request;
                    let mut requested_cut = keyframe_request;
                    loop {
                        let mut capture = tokio::select! {
                            _=stopped.changed() => return Ok(()),
                            capture=moq_video::capture::open(&config) => capture.map_err(source_failure)?,
                        };
                        let source_size = Size::new(capture.width(), capture.height());
                        validate_dimensions(source_size.width, source_size.height)?;
                        let encoded_size = quality::encoded_size(quality.resolution, source_size);
                        counters
                            .width
                            .store(encoded_size.width.into(), Ordering::Relaxed);
                        counters
                            .height
                            .store(encoded_size.height.into(), Ordering::Relaxed);
                        // Some capture backends don't repeat a static desktop. Keep the
                        // latest surface, never a queue of historical frames.
                        let mut last_surface = None;
                        loop {
                            let capture_started = Instant::now();
                            let (frame, replaying) = tokio::select! {
                                biased;
                                _ = stopped.changed() => return Ok(()),
                                frame = capture.read() => {
                                    let frame = frame.map_err(source_failure)?;
                                    if let Some(frame) = &frame {
                                        counters.record_capture_wait(capture_started.elapsed());
                                        counters.record_capture();
                                        anyhow::ensure!(
                                            frame.size() == source_size,
                                            "Размер источника изменился"
                                        );
                                    }
                                    (frame, false)
                                },
                                replay = async {
                                    if !send_pressure.wait_for_video_change(keyframe_request, encoder.is_some()).await {
                                        return false;
                                    }
                                    // Give a moving source two frame intervals to supply a fresher
                                    // image. Only a stalled source needs a replay with a new timeline.
                                    tokio::time::sleep(std::time::Duration::from_millis(70)).await;
                                    true
                                }, if last_surface.is_some() && waiting.is_none() => {
                                    if !replay {
                                        // WGC may stop returning frames while the source is minimized.
                                        // A driver can block in shutdown just as it can in encode.
                                        let _encoding = progress.begin();
                                        if let Some(active) = encoder.take() {
                                            active.retire();
                                        }
                                        adaptive.pause(&counters);
                                        continue;
                                    }
                                    (last_surface.take(), true)
                                },
                            };
                            let packets = if let Some(frame) = frame {
                                let feedback = send_pressure.feedback();
                                if waiting.is_none() && !feedback.video_requested() {
                                    // Do not drain queued predictions to a new audience.
                                    if let Some(active) = encoder.take() {
                                        let _encoding = progress.begin();
                                        active.retire();
                                        adaptive.pause(&counters);
                                    }
                                    last_surface = Some(frame);
                                    continue;
                                }
                                drop(last_surface.take());
                                let _encoding = progress.begin();
                                if replaying && let Some(active) = encoder.take() {
                                    active.retire();
                                }
                                if encoder.is_none() && waiting.is_none() {
                                    adaptive.reset_samples(Instant::now(), feedback);
                                }
                                let encoding_started = Instant::now();
                                let frame = quality::resize_frame(frame, encoded_size)?;
                                let compatible = feedback.hevc_compatible;
                                let selected_mode = match quality.encoder {
                                    campfire_application::screen_share::EncoderMode::Automatic if compatible && !hevc_encoder_failed => campfire_application::screen_share::EncoderMode::HardwareHevc,
                                    campfire_application::screen_share::EncoderMode::Automatic => campfire_application::screen_share::EncoderMode::Hardware,
                                    mode => mode,
                                };
                                if quality.encoder == campfire_application::screen_share::EncoderMode::HardwareHevc && feedback.viewers > 0 && !compatible {
                                    return Err(CaptureError { cause: CaptureFailure::CodecCompatibility, detail: "H.265 не поддерживается всеми зрителями. Выберите автоматический кодек или H.264".into() }.into());
                                }
                                if let Some(active) = encoder.take_if(|active| {
                                    !active.matches_input(&frame) || !active.matches_mode(selected_mode)
                                }) {
                                    active.retire();
                                }
                                // Use the same audience snapshot throughout this frame.
                                // A new software encoder cannot change its opening rate
                                // until its first frame has actually been submitted.
                                let starting_encoder = encoder.is_none();
                                let active_encoder = match encoder.as_mut() {
                                    Some(active) => active,
                                    None => {
                                        let bitrate = adaptive
                                            .prepare_encoder(&counters, feedback);
                                        let prepared = VideoEncoder::for_sharing(
                                            &frame,
                                            quality.frames_per_second,
                                            bitrate,
                                            selected_mode,
                                            idle,
                                        ).or_else(|error| {
                                            if quality.encoder == campfire_application::screen_share::EncoderMode::Automatic && selected_mode == campfire_application::screen_share::EncoderMode::HardwareHevc {
                                                hevc_encoder_failed = true;
                                                VideoEncoder::for_sharing(&frame, quality.frames_per_second, bitrate, campfire_application::screen_share::EncoderMode::Hardware, idle)
                                            } else { Err(error) }
                                        }).map_err(encoder_failure)?;
                                        counters.set_encoder(prepared.backend_name());
                                        encoder.insert(prepared)
                                    }
                                };
                                let selected_mode = if hevc_encoder_failed && quality.encoder == campfire_application::screen_share::EncoderMode::Automatic { campfire_application::screen_share::EncoderMode::Hardware } else { selected_mode };
                                if !starting_encoder && waiting.is_none() {
                                    adaptive.adjust_encoder(
                                        active_encoder,
                                        &counters,
                                        feedback,
                                        |target| {
                                            VideoEncoder::for_sharing(
                                                &frame,
                                                quality.frames_per_second,
                                                target,
                                                selected_mode,
                                                idle,
                                            )
                                        },
                                    ).map_err(encoder_failure)?;
                                }
                                let first_attempt = feedback.keyframe_request != requested_cut;
                                if first_attempt && waiting.is_none() {
                                    active_encoder.request_keyframe();
                                }
                                requested_cut = feedback.keyframe_request;
                                let flush_if_buffered = replaying || first_attempt || waiting.is_some();
                                let packets = match active_encoder.encode_for_share(&frame, flush_if_buffered) {
                                    Ok(packets) => packets,
                                    Err(_) if quality.encoder == campfire_application::screen_share::EncoderMode::Automatic && selected_mode == campfire_application::screen_share::EncoderMode::HardwareHevc => {
                                        hevc_encoder_failed = true;
                                        let bitrate = adaptive.prepare_encoder(&counters, feedback);
                                        let mut fallback = VideoEncoder::for_sharing(&frame, quality.frames_per_second, bitrate, campfire_application::screen_share::EncoderMode::Hardware, idle).map_err(encoder_failure)?;
                                        let packets = fallback.encode_for_share(&frame, flush_if_buffered).map_err(encoder_failure)?;
                                        counters.set_encoder(fallback.backend_name());
                                        encoder = Some(fallback);
                                        packets
                                    }
                                    Err(error) => return Err(encoder_failure(error).into()),
                                };
                                if feedback.keyframe_request != keyframe_request
                                    && packets.iter().any(|packet| {
                                        EncodedVideoPacket::parse(packet.clone()).is_ok_and(|frame| frame.keyframe)
                                    })
                                {
                                    // A driver may delay a requested IDR. If capture then stalls,
                                    // keep this request pending for the single-surface replay.
                                    keyframe_request = feedback.keyframe_request;
                                }
                                last_surface = Some(frame);
                                counters.record_encode_time(encoding_started.elapsed());
                                packets
                            } else {
                                let _encoding = progress.begin();
                                let Some(mut completed) = encoder.take() else {
                                    break;
                                };
                                let packets = completed.drain_packets().map_err(encoder_failure)?;
                                if completed.is_reusable() {
                                    idle.store(completed);
                                }
                                packets
                            };
                            for packet in packets {
                                if waiting.is_some()
                                    && !EncodedVideoPacket::parse(packet.clone())?.keyframe
                                {
                                    continue;
                                }
                                if let Some(activation) = waiting.take() {
                                    if !activation.wait(&mut stopped).await {
                                        return Ok(());
                                    }
                                    adaptive
                                        .reset_samples(Instant::now(), send_pressure.feedback());
                                }
                                let length = packet.len();
                                let enqueue_started = Instant::now();
                                tokio::select! {
                                    biased;
                                    _=stopped.changed() => return Ok(()),
                                    result=sender.send(packet) => {
                                        result.context("Трансляция отключена")?;
                                    }
                                }
                                counters.record_enqueue_wait(enqueue_started.elapsed());
                                counters.record_packet(length);
                                counters.record_frame(encoded_size.width, encoded_size.height);
                            }
                            if encoder.is_none() {
                                break;
                            }
                        }
                        // A resized source is reopened at its new native geometry.
                    }
                })
            })();
            // This process owns a single capture. Only a source resize can
            // reuse its encoder. Flushing here would restart a finished stream.
            let _shutdown = progress.begin();
            // WGC can report a closed source either as a capture failure or
            // through the process stop signal. The encoder is healthy in
            // both cases. Avoid waiting on a failed encoder.
            let finish = match &result {
                Ok(()) => true,
                Err(error) => error.downcast_ref::<CaptureError>().is_some_and(|capture| {
                    matches!(
                        capture.cause,
                        CaptureFailure::Source | CaptureFailure::PermissionDenied
                    )
                }),
            };
            if finish && let Some(active) = encoder.take() {
                active.retire();
            }
            drop(encoder);
            if let Err(error) = result {
                idle.clear();
                eprintln!("capture: {error:#}");
                let _ = error_sender.send(capture_failure(error));
            }
        });
        PendingSharing {
            sharing: Self {
                process: None,
                encoder_progress,
                stop,
                task: Some(task),
                errors,
                stats,
            },
            ready,
            activate,
        }
    }
}
impl Drop for Sharing {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(process) = &self.process {
            process.stop();
        }
        self.task.take();
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    pub async fn linux_x11_capture_reaches_the_isolated_decoder() -> Result<()> {
        use crate::media::video::{Player, encoder_options::EncoderMode};
        use campfire_application::capture_catalog::CaptureJob;
        use std::time::Duration;

        campfire_networking::test_support::validate_ui_fixture_directory()?;
        // A 640x360 preview and an original-size stream have different dimensions.
        let display = moq_video::capture::displays()
            .await?
            .into_iter()
            .next()
            .context("No X11 display for capture")?;
        let source_size = Size::new(display.width, display.height);
        for attempt in 1..=3 {
            let preview = PreviewCapture::start(Source::Display(None))?;
            let deadline = Instant::now() + Duration::from_secs(8);
            let frame = loop {
                if let Some(frame) = preview.poll()? {
                    break frame;
                }
                anyhow::ensure!(
                    Instant::now() < deadline,
                    "X11 preview {attempt} did not arrive from the isolated worker"
                );
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            anyhow::ensure!((frame.width, frame.height) == (640, 360));
            anyhow::ensure!(frame.rgba.len() == 640 * 360 * 4);
            drop(preview);
        }
        let cancelled = PreviewCapture::start(Source::Display(None))?;
        let cancellation_started = Instant::now();
        drop(cancelled);
        anyhow::ensure!(
            cancellation_started.elapsed() < Duration::from_secs(5),
            "Cancelling an X11 preview blocked waiting for capture"
        );

        let (sender, mut packets) = tokio::sync::mpsc::channel(8);
        let pressure = Arc::new(VideoSendPressure::default());
        let mut pending = Sharing::prepare(
            Source::Display(None),
            sender,
            ShareQuality {
                encoder: EncoderMode::Software,
                resolution: campfire_application::screen_share::ShareResolution::Original,
                frames_per_second: 30,
                minimum_bitrate_mbps: 2,
                bitrate_limit_mbps: Some(5),
            },
            pressure.clone(),
            &Arc::default(),
        );
        let deadline = Instant::now() + Duration::from_secs(12);
        while !pending.ready()? {
            anyhow::ensure!(Instant::now() < deadline, "X11 capture did not start");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let sharing = pending.activate();
        let initial = tokio::time::timeout(Duration::from_secs(3), packets.recv())
            .await?
            .context("No activation sample")?;
        anyhow::ensure!(EncodedVideoPacket::parse(initial.bytes)?.keyframe);
        anyhow::ensure!(
            tokio::time::timeout(Duration::from_millis(300), packets.recv())
                .await
                .is_err(),
            "Encoding continued without a viewer or a local preview"
        );
        pressure.set_local_preview(true);
        let player = Player::new();
        let mut presented = 0;
        while presented < 10
            || sharing
                .stats
                .captured_frames_per_second
                .load(Ordering::Relaxed)
                == 0
        {
            anyhow::ensure!(
                Instant::now() < deadline,
                "Captured frames were not decoded"
            );
            if let Ok(error) = player.errors.try_recv() {
                anyhow::bail!("{error}");
            }
            if let Ok(Some(packet)) =
                tokio::time::timeout(Duration::from_millis(100), packets.recv()).await
            {
                player.submit(packet.bytes);
            }
            if let Some(frame) = player.take_latest() {
                anyhow::ensure!(
                    frame.size() == source_size,
                    "Decoded {:?}, expected {source_size:?}",
                    frame.size()
                );
                presented += 1;
            }
        }
        let stages = sharing.stats.source_stages();
        anyhow::ensure!(
            stages.capture_wait_us.is_some()
                && stages.encode_us.is_some()
                && stages.enqueue_wait_us.is_some(),
            "Capture worker timings did not reach the application"
        );
        // Enter the tray while already encoding. Drain in-flight packets and
        // require an idle interval, then a new decodable start on restoration.
        pressure.set_local_preview(false);
        let idle_deadline = Instant::now() + Duration::from_secs(3);
        while let Ok(packet) =
            tokio::time::timeout(Duration::from_millis(300), packets.recv()).await
        {
            packet.context("Capture closed while hidden")?;
            anyhow::ensure!(
                Instant::now() < idle_deadline,
                "Hidden preview kept encoding"
            );
        }
        pressure.set_local_preview(true);
        let restored = tokio::time::timeout(Duration::from_secs(3), packets.recv())
            .await?
            .context("No frame after restoring the local preview")?;
        anyhow::ensure!(EncodedVideoPacket::parse(restored.bytes)?.keyframe);
        pressure.set_audience(1, false);
        pressure.set_local_preview(false);
        for _ in 0..15 {
            tokio::time::timeout(Duration::from_secs(2), packets.recv())
                .await?
                .context("Remote viewer lost the stream with a hidden local preview")?;
        }
        println!(
            "X11 {source_size:?} preview IPC (3 captures and immediate cancellation), H.264 encode/decode and playout ({presented} frames), pause, keyframe and remote viewer passed"
        );
        Ok(())
    }

    pub async fn a_ready_source_waits_for_activation_and_can_still_be_cancelled() {
        for activate_source in [true, false] {
            let (stop, mut stopped) = watch::channel(false);
            let (report_ready, ready) = oneshot::channel();
            let (activate, wait_for_activation) = oneshot::channel();
            let candidate = AwaitingActivation {
                ready: report_ready,
                activate: wait_for_activation,
            };
            let worker = tokio::spawn(async move { candidate.wait(&mut stopped).await });
            ready.await.unwrap();
            assert!(!worker.is_finished());
            if activate_source {
                activate.send(()).unwrap();
            } else {
                stop.send(true).unwrap();
            }
            assert_eq!(worker.await.unwrap(), activate_source);
        }
    }
}
