use super::*;
use crate::media::codec_process::{CaptureSource, CaptureStatus, Client, Command, Control, Reply};
use campfire_networking::video_wire::{CapturedVideo, VideoEgressFeedback};
use std::time::Duration;

impl Sharing {
    pub(crate) fn prepare(
        source: Source,
        sender: tokio::sync::mpsc::Sender<CapturedVideo>,
        quality: ShareQuality,
        pressure: Arc<VideoSendPressure>,
        workers: &Arc<CodecWorkers<VideoEncoder>>,
    ) -> PendingSharing {
        let (stop, mut stopped) = watch::channel(false);
        let (report_ready, ready) = oneshot::channel();
        let (activate, wait_for_activation) = oneshot::channel();
        let (report_error, errors) = mpsc::channel();
        let stats = Arc::new(StreamStatistics::default());
        let control = Control::default();
        let client = CaptureClient {
            sender,
            pressure,
            stats: stats.clone(),
            control: control.clone(),
            activation: Some(AwaitingActivation {
                ready: report_ready,
                activate: wait_for_activation,
            }),
        };
        let task = workers.start(move |_| {
            if let Err(error) = client.run(source, quality, &mut stopped)
                && !*stopped.borrow()
            {
                let _ = report_error.send(capture_failure(error));
            }
        });
        PendingSharing {
            sharing: Self {
                process: Some(control),
                encoder_progress: Arc::default(),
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

struct CaptureClient {
    sender: tokio::sync::mpsc::Sender<CapturedVideo>,
    pressure: Arc<VideoSendPressure>,
    stats: Arc<StreamStatistics>,
    control: Control,
    activation: Option<AwaitingActivation>,
}

impl CaptureClient {
    fn run(
        mut self,
        source: Source,
        quality: ShareQuality,
        stopped: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        let source = match source {
            Source::Display(id) => CaptureSource::Display(id),
            Source::Window(id) => CaptureSource::Window(id),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let mut client = Client::start(&self.control)?;
        let (reply, _) = client.call(
            &Command::Capture {
                source,
                quality,
                feedback: self.pressure.feedback(),
            },
            &[],
        )?;
        anyhow::ensure!(matches!(reply, Reply::Ready), "Не удалось запустить захват");
        while !*stopped.borrow() {
            let (reply, bytes) = client.call(&Command::Next(self.pressure.feedback()), &[])?;
            let Reply::Video(status) = reply else {
                anyhow::bail!("Неверный ответ процесса захвата")
            };
            self.stats.width.store(status.width, Ordering::Relaxed);
            self.stats.set_child_stages(status.stages);
            self.stats.height.store(status.height, Ordering::Relaxed);
            self.stats
                .captured_frames_per_second
                .store(status.capture_fps, Ordering::Relaxed);
            self.stats
                .target_bits_per_second
                .store(status.bitrate, Ordering::Relaxed);
            self.stats
                .bitrate_adjustment_unavailable
                .store(status.fixed_rate, Ordering::Relaxed);
            if let Some(backend) = status.backend {
                self.stats.set_encoder(&backend);
            }
            if bytes.is_empty() {
                continue;
            }
            if let Some(gate) = self.activation.take()
                && !runtime.block_on(gate.wait(stopped))
            {
                break;
            }
            let length = bytes.len();
            let enqueue_started = Instant::now();
            let frame = CapturedVideo::new(bytes.into(), stopped.clone());
            let sent = runtime.block_on(async {
                tokio::select! {
                    biased;
                    _ = stopped.changed() => Ok(false),
                    result = self.sender.send(frame) => result.map(|_|true).context("Трансляция отключена"),
                }
            })?;
            if !sent {
                break;
            }
            self.stats.record_enqueue_wait(enqueue_started.elapsed());
            self.stats.record_packet(length);
            self.stats
                .record_frame(status.width as u32, status.height as u32);
        }
        Ok(())
    }
}

// WGC waits on sub-frame deadlines. In a standalone worker Windows gives
// these waits its default coarse resolution unless the worker requests it.
#[cfg(windows)]
struct CaptureClock(bool);
#[cfg(windows)]
impl CaptureClock {
    fn start(fps: u32) -> Self {
        Self(fps == 60 && unsafe { windows::Win32::Media::timeBeginPeriod(1) } == 0)
    }
}
#[cfg(windows)]
impl Drop for CaptureClock {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::Media::timeEndPeriod(1) };
        }
    }
}

#[cfg(windows)]
struct CaptureWindow {
    handle: usize,
    owner: (u32, u32),
}

#[cfg(windows)]
impl CaptureWindow {
    fn new(selector: &str) -> Result<Self> {
        let handle = selector
            .strip_prefix("window:")
            .unwrap_or(selector)
            .parse()
            .context("Не удалось определить окно источника трансляции")?;
        let owner = Self::owner(handle);
        anyhow::ensure!(owner.0 != 0, "Окно источника трансляции закрыто");
        Ok(Self { handle, owner })
    }

    fn owner(handle: usize) -> (u32, u32) {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetWindowThreadProcessId};

        let mut process_id = 0;
        let thread_id =
            unsafe { GetWindowThreadProcessId(HWND(handle as *mut _), Some(&mut process_id)) };
        (thread_id, process_id)
    }

    fn check_open(&self) -> Result<()> {
        anyhow::ensure!(
            Self::owner(self.handle) == self.owner,
            "Окно источника трансляции закрыто"
        );
        Ok(())
    }
}

pub(crate) struct CaptureServer {
    pending: Option<PendingSharing>,
    active: Option<Sharing>,
    packets: tokio::sync::mpsc::Receiver<Bytes>,
    pressure: Arc<VideoSendPressure>,
    runtime: tokio::runtime::Runtime,
    #[cfg(windows)]
    _clock: CaptureClock,
    #[cfg(windows)]
    window: Option<CaptureWindow>,
}
impl CaptureServer {
    pub(crate) fn new(
        source: CaptureSource,
        quality: ShareQuality,
        feedback: VideoEgressFeedback,
    ) -> Result<Self> {
        anyhow::ensure!(
            [30, 60].contains(&quality.frames_per_second)
                && quality.minimum_bitrate_mbps <= 100
                && quality.bitrate_limit_mbps.is_none_or(|limit| (quality
                    .minimum_bitrate_mbps
                    .max(5)
                    ..=100)
                    .contains(&limit)),
            "Неверное качество трансляции"
        );
        #[cfg(windows)]
        let window = match &source {
            CaptureSource::Display(_) => None,
            CaptureSource::Window(selector) => Some(CaptureWindow::new(selector)?),
        };
        let source = match source {
            CaptureSource::Display(id) => Source::Display(id),
            CaptureSource::Window(id) => Source::Window(id),
        };
        let (sender, packets) = tokio::sync::mpsc::channel(1);
        #[cfg(windows)]
        let clock = CaptureClock::start(quality.frames_per_second);
        let pressure = Arc::new(VideoSendPressure::default());
        pressure.update_from_client(feedback);
        let pending =
            Sharing::prepare_local(source, sender, quality, pressure.clone(), &Arc::default());
        Ok(Self {
            #[cfg(windows)]
            _clock: clock,
            #[cfg(windows)]
            window,
            pending: Some(pending),
            active: None,
            packets,
            pressure,
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?,
        })
    }
    pub(crate) fn next(&mut self, feedback: VideoEgressFeedback) -> Result<(Reply, Bytes)> {
        self.pressure.update_from_client(feedback);
        if let Some(pending) = self.pending.as_mut()
            && pending.ready()?
        {
            self.active = self.pending.take().map(PendingSharing::activate);
        }
        let sharing = self
            .active
            .as_ref()
            .or_else(|| self.pending.as_ref().map(|pending| &pending.sharing))
            .context("Источник захвата закрыт")?;
        sharing.encoder_progress.check(Instant::now())?;
        if let Ok(error) = sharing.errors.try_recv() {
            return Err(error.into());
        }
        let packet = match self.runtime.block_on(async {
            tokio::time::timeout(Duration::from_millis(40), self.packets.recv()).await
        }) {
            Ok(Some(packet)) => packet,
            Err(_) => Bytes::new(),
            Ok(None) => {
                // The capture might have failed while waiting for its next packet.
                if let Ok(error) = sharing.errors.try_recv() {
                    return Err(error.into());
                }
                anyhow::bail!("Захват завершён");
            }
        };
        sharing.encoder_progress.check(Instant::now())?;
        let stats = &sharing.stats;
        #[cfg(windows)]
        if let Some(window) = &self.window {
            window.check_open()?;
        }
        Ok((
            Reply::Video(CaptureStatus {
                capture_fps: stats.capture_rate(),
                stages: stats.source_stages(),
                width: stats.width.load(Ordering::Relaxed),
                height: stats.height.load(Ordering::Relaxed),
                bitrate: stats.target_bits_per_second.load(Ordering::Relaxed),
                fixed_rate: stats.bitrate_adjustment_unavailable.load(Ordering::Relaxed),
                backend: stats.encoder_name(),
            }),
            packet,
        ))
    }
}
