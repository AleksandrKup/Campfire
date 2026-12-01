use super::{Controller, DesktopRoomWorkspace, Intent, Monitor};
use crate::platform::{
    AudioApplicationsResult, Catalog, GraphicsScan, Media, Preview as LocalPreview,
};
use bytes::Bytes;
use campfire_application::{
    capture_catalog::{CaptureSources, PreviewFrame, ScreenSource, SourceList},
    devices::GraphicsAdapter,
    screen_share::{AudioApplicationId, Error, Preview, Request, Workspace},
    session::{CommandSink, SessionId},
};
use campfire_networking::room::Command;
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

type PreviewResult = Result<PreviewFrame, Error>;
type PreviewCompletion = SyncSender<PreviewResult>;
type PreviewCapture = LocalPreview;

pub(in super::super) struct Requests {
    sources: CaptureSources<Catalog>,
    graphics: Option<GraphicsScan>,
    preview: Option<Receiver<PreviewResult>>,
    applications: Option<Receiver<AudioApplicationsResult>>,
}

impl Requests {
    pub(in super::super) fn new(media: Arc<dyn Media>) -> Self {
        Self {
            sources: CaptureSources::new(Catalog(media)),
            graphics: None,
            preview: None,
            applications: None,
        }
    }
}

impl Workspace for DesktopRoomWorkspace {
    fn refresh_share_sources(&mut self) -> Result<(), Error> {
        self.sharing.sources.refresh().map_err(|error| {
            eprintln!("screen sources: {error:#}");
            Error::Catalog
        })
    }

    fn poll_share_sources(&mut self) -> Option<Result<SourceList<ScreenSource>, Error>> {
        self.sharing.sources.poll().transpose().map(|result| {
            result.map_err(|error| {
                eprintln!("screen sources: {error:#}");
                Error::Catalog
            })
        })
    }

    fn scan_graphics_adapters(&mut self) -> Result<(), Error> {
        self.sharing.graphics = Some(self.media.scan_graphics().map_err(graphics_error)?);
        Ok(())
    }

    fn poll_graphics_adapters(&mut self) -> Option<Result<Vec<GraphicsAdapter>, Error>> {
        let result = self.sharing.graphics.as_ref()?.poll().transpose()?;
        self.sharing.graphics = None;
        Some(result.map_err(graphics_error))
    }

    fn supports_share_preview(&self, source: &ScreenSource) -> bool {
        self.sharing.sources.supports_preview(source)
    }

    fn request_share_preview(&mut self, preview: Preview) -> Result<(), Error> {
        let (complete, result) = mpsc::sync_channel(1);
        self.queue(Intent::SharePreview(preview, complete))
            .map_err(Error::Queue)?;
        self.sharing.preview = Some(result);
        Ok(())
    }

    fn poll_share_preview(&mut self) -> Option<PreviewResult> {
        let result = receive(self.sharing.preview.as_ref()?);
        if result.is_some() {
            self.sharing.preview = None;
        }
        result
    }

    fn cancel_share_preview(&mut self) {
        if self.sharing.preview.take().is_some() {
            let _ = self.queue(Intent::CancelSharePreview);
        }
    }

    fn uses_audio_application_list(&self) -> bool {
        self.media.uses_audio_application_list()
    }

    fn refresh_share_audio_applications(&mut self) -> Result<(), Error> {
        let (complete, result) = mpsc::sync_channel(1);
        self.queue(Intent::ShareAudioApplications(complete))
            .map_err(Error::Queue)?;
        self.sharing.applications = Some(result);
        Ok(())
    }

    fn poll_share_audio_applications(
        &mut self,
    ) -> Option<Result<SourceList<AudioApplicationId>, Error>> {
        let result = match self.sharing.applications.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(Error::Audio),
        };
        self.sharing.applications = None;
        Some(result)
    }

    fn screen_share(&mut self, session: SessionId, request: Request) -> Result<(), Error> {
        self.queue(Intent::ScreenShare(session, request))
            .map_err(Error::Queue)
    }
}

fn graphics_error(error: anyhow::Error) -> Error {
    eprintln!("graphics adapters: {error:#}");
    Error::GraphicsAdapters
}

pub(in super::super) enum PreviewJob {
    Local(PreviewCapture, PreviewCompletion),
    AwaitingFrame {
        monitor: Arc<Monitor>,
        frame: Receiver<Bytes>,
        complete: PreviewCompletion,
        deadline: Instant,
    },
}

impl Controller {
    pub(in super::super) fn request_share_preview(
        &mut self,
        preview: Preview,
        complete: PreviewCompletion,
    ) {
        self.cancel_share_preview();
        let result = match preview {
            Preview::Local(source) => self
                .media
                .preview(source)
                .map(|capture| {
                    self.share_preview = Some(PreviewJob::Local(capture, complete.clone()));
                })
                .map_err(|error| {
                    eprintln!("screen preview: {error:#}");
                    Error::Preview
                }),
            Preview::Remote { session, peer } => self
                .room
                .as_ref()
                .filter(|room| room.room.is_some() && room.connection.identity() == session)
                .and_then(|room| {
                    room.sharing
                        .monitors
                        .get(&peer)
                        .map(|stream| (&room.connection, &stream.monitor))
                })
                .ok_or(Error::NotConnected)
                .and_then(|(connection, monitor)| {
                    let (sender, frame) = mpsc::sync_channel(1);
                    monitor.request(sender);
                    if let Err(error) = connection.try_send(Command::RequestVideoKeyframe(peer)) {
                        monitor.cancel();
                        return Err(Error::Queue(error));
                    }
                    self.share_preview = Some(PreviewJob::AwaitingFrame {
                        monitor: monitor.clone(),
                        frame,
                        complete: complete.clone(),
                        deadline: Instant::now() + Duration::from_secs(5),
                    });
                    Ok(())
                }),
        };
        if let Err(error) = result {
            let _ = complete.try_send(Err(error));
        }
    }

    pub(in super::super) fn cancel_share_preview(&mut self) {
        if let Some(PreviewJob::AwaitingFrame { monitor, .. }) = self.share_preview.take() {
            monitor.cancel();
        }
    }

    pub(in super::super) fn poll_share_preview(&mut self) {
        if self
            .preview_decoder
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(decoder) = self.preview_decoder.take()
        {
            let _ = decoder.join();
        }
        let Some(job) = self.share_preview.as_ref() else {
            return;
        };
        match job {
            PreviewJob::Local(capture, completion) => {
                let result = match capture.poll() {
                    Ok(None) => return,
                    Ok(Some(frame)) => Ok(frame),
                    Err(error) => {
                        eprintln!("screen preview: {error:#}");
                        Err(Error::Preview)
                    }
                };
                let _ = completion.try_send(result);
                self.share_preview = None;
            }
            PreviewJob::AwaitingFrame {
                monitor,
                frame,
                complete,
                deadline,
            } => {
                match frame.try_recv() {
                    Err(TryRecvError::Empty) if Instant::now() < *deadline => return,
                    Err(_) => {
                        let _ = complete.try_send(Err(Error::Timeout));
                    }
                    Ok(packet) => {
                        let responder = complete.clone();
                        if self.preview_decoder.is_some() {
                            let _ = complete.try_send(Err(Error::Preview));
                            monitor.cancel();
                            self.share_preview = None;
                            return;
                        }
                        let media = self.media.clone();
                        match std::thread::Builder::new()
                            .name("campfire-share-check-preview".into())
                            .spawn(move || {
                                let frame = media.decode_preview(packet).map_err(|error| {
                                    eprintln!("remote screen preview: {error:#}");
                                    Error::Preview
                                });
                                let _ = responder.try_send(frame);
                            }) {
                            Ok(worker) => self.preview_decoder = Some(worker),
                            Err(error) => {
                                eprintln!("remote screen preview worker: {error}");
                                let _ = complete.try_send(Err(Error::Preview));
                            }
                        }
                    }
                }
                monitor.cancel();
                self.share_preview = None;
            }
        }
    }
}

fn receive(receiver: &Receiver<PreviewResult>) -> Option<PreviewResult> {
    match receiver.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err(Error::Preview)),
    }
}
