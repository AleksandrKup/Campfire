use super::{Controller, DesktopRoomWorkspace, Intent, WorkspaceVoice};
use crate::platform::{AudioStart, RoomMedia, VideoCapture, VideoPreparation};
use crate::profile_settings::{Settings, StreamVolume, persist_preferences};
use campfire_application::{
    capture_catalog::ScreenSource,
    room::RoomEvent,
    screen_share::{
        EncoderMode, Error, Event, Outgoing, PendingShare, Preferences, Readiness, Request,
        ScreenAudioSelection, ShareQuality, StartRequest,
    },
    session::{CommandSink, QueueUnavailable, SessionId},
};
use campfire_networking::{
    room::{Command, Presence},
    session::RoomConnection,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

mod preview;
mod telemetry;
pub(super) use crate::platform::AudioApplicationsCompletion as ApplicationsCompletion;
pub(super) use preview::{PreviewJob, Requests};
pub(super) mod playback;
use playback::{Monitor, WatchSource, WatchedStream};

pub fn preferences(settings: &crate::profile_settings::Settings) -> Preferences {
    let limit = settings.screen_bitrate_limit();
    Preferences {
        audio_enabled: settings.share_audio,
        audio_source: settings.share_audio_source,
        quality: ShareQuality {
            encoder: settings.screen_encoder,
            resolution: settings.screen_resolution,
            frames_per_second: settings.screen_frames_per_second.clamp(1, 60),
            minimum_bitrate_mbps: settings.screen_minimum_mbps.min(limit.unwrap_or(100)),
            bitrate_limit_mbps: limit,
        },
    }
}

pub(super) fn remember_preferences(
    settings: &mut Settings,
    directory: &std::path::Path,
    next: Preferences,
) -> Result<(), Error> {
    let previous = preferences(settings);
    if previous == next {
        return Ok(());
    }
    let writer = |settings: &mut Settings, values: Preferences| {
        settings.screen_encoder = values.quality.encoder;
        settings.screen_resolution = values.quality.resolution;
        settings.screen_frames_per_second = values.quality.frames_per_second;
        settings.screen_minimum_mbps = values.quality.minimum_bitrate_mbps;
        settings.share_audio = values.audio_enabled;
        settings.share_audio_source = values.audio_source;
    };
    let old_limit = settings.screen_megabits_per_second;
    let old_automatic = settings.screen_automatic_bitrate;
    writer(settings, next);
    settings.screen_automatic_bitrate = Some(next.quality.bitrate_limit_mbps.is_none());
    if let Some(limit) = next.quality.bitrate_limit_mbps {
        settings.screen_megabits_per_second = limit;
    }
    if let Err(error) = persist_preferences(directory, settings) {
        writer(settings, previous);
        settings.screen_megabits_per_second = old_limit;
        settings.screen_automatic_bitrate = old_automatic;
        eprintln!("share preferences: {error:#}");
        return Err(Error::Save);
    }
    Ok(())
}

impl Controller {
    pub(super) fn apply_screen_share(&mut self, identity: SessionId, request: Request) {
        let Some(session) = &mut self.room else {
            self.output.send(RoomEvent::ScreenShare {
                session: identity,
                event: Event::Failed(Error::NotConnected),
            });
            return;
        };
        if session.connection.identity() != identity || session.room.is_none() {
            self.output.send(RoomEvent::ScreenShare {
                session: identity,
                event: Event::Failed(Error::NotConnected),
            });
            return;
        }
        let sharing = &mut session.sharing;
        let result = match request {
            Request::Start(request) => {
                let audio = if self.media.uses_audio_application_list()
                    && request.audio == Some(ScreenAudioSelection::OtherWindow)
                {
                    request
                        .audio_application
                        .ok_or(Error::Audio)
                        .and_then(|application| {
                            self.share_audio_applications
                                .prepare(application, &session.connection)
                        })
                        .map(Some)
                } else {
                    request
                        .audio
                        .map(|choice| {
                            self.media.prepare_audio(
                                choice,
                                &request.source,
                                request.audio_window.as_deref(),
                                &session.connection,
                            )
                        })
                        .transpose()
                        .map_err(|error| {
                            eprintln!("screen audio source: {error:#}");
                            Error::Audio
                        })
                };
                audio
                    .map(|audio| sharing.start(request, audio, &session.connection, &self.settings))
            }
            Request::Stop => {
                self.output.send(RoomEvent::ScreenShare {
                    session: identity,
                    event: sharing.stop(),
                });
                Ok(())
            }
            Request::LocalPreviewVisible(visible) => {
                sharing.set_local_preview_visible(&session.own_id, &session.connection, visible);
                Ok(())
            }
            Request::StopMonitoring => {
                sharing.clear_monitors(&session.connection, &mut session.voice, |peer| {
                    self.output.send(RoomEvent::ScreenShare {
                        session: identity,
                        event: Event::MonitorStopped(peer),
                    });
                });
                Ok(())
            }
            Request::Monitor { peer, enabled } => {
                let local = peer == session.own_id;
                let result = if enabled {
                    let source = if local {
                        sharing.active.is_some().then_some(WatchSource::Local)
                    } else {
                        WatchSource::remote(&session.members, &peer)
                    };
                    source.ok_or(Error::NotConnected).and_then(|source| {
                        sharing.watch(
                            &peer,
                            &session.connection,
                            &mut session.voice,
                            &self.settings,
                            source,
                        )
                    })
                } else {
                    sharing.unwatch(&peer, &session.connection, &mut session.voice);
                    Ok(())
                };
                if let Err(error) = result {
                    self.output.send(RoomEvent::ScreenShare {
                        session: identity,
                        event: Event::MonitorFailed { peer, error },
                    });
                    return;
                }
                result.map(|()| {
                    if local && self.settings.hide_own_stream == enabled {
                        self.settings.hide_own_stream = !enabled;
                        if let Err(error) =
                            persist_preferences(&self.paths.settings, &self.settings)
                        {
                            self.settings.hide_own_stream = enabled;
                            eprintln!("own stream visibility: {error:#}");
                            self.output.send(RoomEvent::ScreenShare {
                                session: identity,
                                event: Event::Failed(Error::Save),
                            });
                        }
                    }
                    let event = sharing.monitors.get(&peer).map_or_else(
                        || Event::MonitorStopped(peer.clone()),
                        |stream| Event::Incoming(stream.snapshot(&peer)),
                    );
                    self.output.send(RoomEvent::ScreenShare {
                        session: identity,
                        event,
                    });
                })
            }
            Request::PreviewVolume { peer, volume } => {
                if let Some(stream) = sharing.monitors.get_mut(&peer) {
                    stream.volume = volume.min(200);
                    session.voice.screen_volume(&peer, stream.gain());
                    Ok(())
                } else {
                    Err(Error::NotConnected)
                }
            }
            Request::SetVolume { peer, volume, mute } => {
                if let Some(stream) = sharing.monitors.get_mut(&peer) {
                    let volume = volume.min(200);
                    let muted = mute.apply(stream.muted);
                    let previous = self.settings.stream_volumes.insert(
                        peer.clone(),
                        StreamVolume {
                            volume: f32::from(volume) / 100.0,
                            muted,
                        },
                    );
                    if let Err(error) = persist_preferences(&self.paths.settings, &self.settings) {
                        eprintln!("stream volume: {error:#}");
                        if let Some(previous) = previous {
                            self.settings.stream_volumes.insert(peer, previous);
                        } else {
                            self.settings.stream_volumes.remove(&peer);
                        }
                        Err(Error::Save)
                    } else {
                        stream.volume = volume;
                        stream.muted = muted;
                        session.voice.screen_volume(&peer, stream.gain());
                        self.output.send(RoomEvent::ScreenShare {
                            session: identity,
                            event: Event::Incoming(stream.snapshot(&peer)),
                        });
                        Ok(())
                    }
                } else {
                    Err(Error::NotConnected)
                }
            }
        };
        if let Err(error) = result {
            self.output.send(RoomEvent::ScreenShare {
                session: identity,
                event: Event::Failed(error),
            });
        }
    }
}

type ActiveCapture = (
    Box<dyn VideoCapture>,
    Option<Box<dyn campfire_application::screen_share::AudioCaptureStatus>>,
);

#[derive(Default)]
enum ShareStop {
    #[default]
    Clear,
    Waiting(tokio::sync::oneshot::Receiver<()>),
    Closed,
}

enum PendingVideo {
    AfterStop {
        source: ScreenSource,
        deadline: Instant,
    },
    Preparing(PendingShare<VideoPreparation>),
}

impl PendingVideo {
    fn start(
        source: ScreenSource,
        encoder: EncoderMode,
        can_activate: bool,
        now: Instant,
        prepare: impl FnOnce(ScreenSource) -> VideoPreparation,
    ) -> Self {
        let deadline = now + Duration::from_secs(45);
        // Forced HEVC checks viewer compatibility before its first frame.
        // The previous audience is still visible until the actor confirms Stop.
        if encoder == EncoderMode::HardwareHevc && !can_activate {
            Self::AfterStop { source, deadline }
        } else {
            Self::Preparing(PendingShare::new(prepare(source), deadline))
        }
    }

    fn poll(
        &mut self,
        now: Instant,
        can_activate: bool,
        prepare: impl FnOnce(ScreenSource) -> VideoPreparation,
    ) -> Readiness<anyhow::Error> {
        match self {
            Self::Preparing(pending) => pending.poll_for_activation(now, can_activate),
            Self::AfterStop { deadline, .. } if now >= *deadline => Readiness::TimedOut,
            Self::AfterStop { .. } if !can_activate => Readiness::Waiting,
            Self::AfterStop { source, deadline } => {
                let mut pending = PendingShare::new(prepare(source.clone()), *deadline);
                let state = pending.poll(now);
                *self = Self::Preparing(pending);
                state
            }
        }
    }
}

pub(super) struct Session {
    pending: Option<(PendingVideo, Preferences, Option<AudioStart>)>,
    applied_preferences: Option<Preferences>,
    active: Option<ActiveCapture>,
    media: Box<dyn RoomMedia>,
    monitors: HashMap<String, WatchedStream>,
    local_preview_suspended: bool,

    telemetry: telemetry::Telemetry,
    pending_unwatch: Vec<String>,
    next_sample: Instant,
    last_reported: Outgoing,
    previous_audio_drops: Option<(u64, u64)>,
    pub(super) advertised: (bool, bool),
    stop_delivery: ShareStop,
    pub(super) hevc_advertised: Option<bool>,
    pub(super) hevc_failed: bool,
}

impl Session {
    pub(super) fn supports_hevc_decode(&self) -> bool {
        !self.hevc_failed && self.media.supports_hevc_decode()
    }
    pub(super) fn busy_for_update(&self) -> bool {
        self.pending.is_some() || self.active.is_some() || !self.monitors.is_empty()
    }

    pub(super) fn new(media: Box<dyn RoomMedia>) -> Self {
        Self {
            pending: None,
            applied_preferences: None,
            active: None,
            media,
            monitors: HashMap::new(),
            local_preview_suspended: false,

            telemetry: Default::default(),
            pending_unwatch: Vec::new(),
            next_sample: Instant::now(),
            last_reported: Outgoing::Idle,
            previous_audio_drops: None,
            advertised: (false, false),
            stop_delivery: ShareStop::Clear,
            hevc_advertised: None,
            hevc_failed: false,
        }
    }
    pub(super) fn is_watching(&self) -> bool {
        !self.monitors.is_empty()
    }

    pub(super) fn player_count(&self) -> usize {
        self.monitors.len()
    }

    pub(super) fn encoder_backend(
        &self,
    ) -> Option<campfire_application::diagnostics::EncoderBackend> {
        self.active.as_ref()?.0.encoder_backend()
    }

    pub(super) fn take_applied_preferences(&mut self) -> Option<Preferences> {
        self.applied_preferences.take()
    }

    pub(super) fn preview_own_stream(
        &mut self,
        peer: &str,
        connection: &RoomConnection,
        voice: &mut WorkspaceVoice,
        settings: &Settings,
        replacing: bool,
    ) -> Option<Event> {
        if settings.hide_own_stream {
            return None;
        }
        // A suspended decoder misses the new source's opening keyframe.
        // Retire its old picture only once the replacement is ready.
        if replacing
            && self.local_preview_suspended
            && self.monitors.get(peer).is_some_and(|stream| stream.local)
        {
            self.unwatch(peer, connection, voice);
        }
        Some(
            match self.watch(peer, connection, voice, settings, WatchSource::Local) {
                Ok(()) => Event::Incoming(self.monitors.get(peer)?.snapshot(peer)),
                Err(error) => Event::Failed(error),
            },
        )
    }
    pub(super) fn presence(&self) -> (bool, bool) {
        (
            self.active.is_some(),
            self.active
                .as_ref()
                .is_some_and(|(_, audio)| audio.is_some()),
        )
    }

    pub(super) fn publish_presence(
        &mut self,
        commands: &dyn CommandSink<Command>,
        mut build: impl FnMut() -> Presence,
    ) -> bool {
        if matches!(self.stop_delivery, ShareStop::Closed) {
            return false;
        }
        let capture = self.presence();
        let result = commands.try_send_with(&mut || {
            let mut presence = build();
            presence.sharing = capture.0;
            presence.system_audio = capture.1;
            self.fill_media_report(&mut presence);
            if self.advertised.0 && !capture.0 {
                let (cleared, receipt) = tokio::sync::oneshot::channel();
                self.stop_delivery = ShareStop::Waiting(receipt);
                Command::ShareStopped { presence, cleared }
            } else {
                Command::Presence(presence)
            }
        });
        match result {
            Ok(()) => self.advertised = capture,
            Err(QueueUnavailable::Full) => return false,
            Err(QueueUnavailable::Closed) => {
                self.stop_delivery = ShareStop::Closed;
                return false;
            }
        }
        true
    }

    fn can_activate(&mut self) -> Result<bool, Error> {
        use tokio::sync::oneshot::error::TryRecvError;
        if let ShareStop::Waiting(receipt) = &mut self.stop_delivery {
            match receipt.try_recv() {
                Ok(()) => self.stop_delivery = ShareStop::Clear,
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Closed) => self.stop_delivery = ShareStop::Closed,
            }
        }
        if matches!(self.stop_delivery, ShareStop::Closed) {
            return Err(Error::NotConnected);
        }
        // A full command queue leaves the previous share advertised. A
        // direct source change keeps its active producer and subscriptions.
        Ok(self.active.is_some() || !self.advertised.0)
    }

    fn start(
        &mut self,
        request: StartRequest,
        audio: Option<AudioStart>,
        connection: &RoomConnection,
        settings: &Settings,
    ) {
        let preferences = Preferences {
            quality: request.quality,
            audio_enabled: request.audio.is_some(),
            audio_source: request.audio.unwrap_or(settings.share_audio_source),
        };
        let video = PendingVideo::start(
            request.source,
            preferences.quality.encoder,
            self.can_activate() == Ok(true),
            Instant::now(),
            |source| {
                self.media
                    .prepare_video(source, preferences.quality, connection)
            },
        );
        self.pending = Some((video, preferences, audio));
    }

    pub(super) fn stop_for_call_end(&mut self) -> Option<Event> {
        (self.active.is_some() || self.pending.is_some()).then(|| self.stop())
    }

    fn stop(&mut self) -> Event {
        self.active = None;
        self.pending = None;
        self.media.release_idle_encoders();
        self.last_reported = Outgoing::Idle;
        Event::Outgoing(self.last_reported)
    }

    pub(super) fn poll(
        &mut self,
        connection: &RoomConnection,
        members: &[campfire_networking::room::Member],
        voice: &mut WorkspaceVoice,
        own_id: &str,
        settings: &Settings,
        mut publish: impl FnMut(Event),
    ) {
        let now = Instant::now();
        self.pending_unwatch.retain(|peer| {
            matches!(
                connection.try_send(Command::Watch {
                    peer: peer.clone(),
                    enabled: false,
                }),
                Err(QueueUnavailable::Full)
            )
        });
        if self.last_reported != Outgoing::Starting && self.pending.is_some() {
            self.last_reported = Outgoing::Starting;
            publish(Event::Outgoing(Outgoing::Starting));
        }
        let activation = self.can_activate();
        if self.pending.is_some()
            && let Err(error) = activation
        {
            self.pending = None;
            publish(Event::Failed(error));
        }
        if let Some((pending, preferences, _)) = &mut self.pending {
            match pending.poll(now, activation == Ok(true), |source| {
                self.media
                    .prepare_video(source, preferences.quality, connection)
            }) {
                Readiness::Waiting => {}
                Readiness::Ready => {
                    if let Some((PendingVideo::Preparing(pending), preferences, audio)) =
                        self.pending.take()
                    {
                        let replacing = self.active.take().is_some();
                        if let Some(event) =
                            self.preview_own_stream(own_id, connection, voice, settings, replacing)
                        {
                            publish(event);
                        }
                        let video = pending.into_preparation().0.activate();
                        self.active = Some((video, audio.map(|start| start())));
                        self.applied_preferences = Some(preferences);
                        self.previous_audio_drops = None;
                        self.next_sample = now;
                    }
                }
                Readiness::TimedOut => {
                    self.pending = None;
                    publish(Event::Failed(Error::Timeout));
                }
                Readiness::Failed(error) => {
                    use campfire_application::screen_share::{CaptureError, CaptureFailure};
                    eprintln!("screen capture: {error:#}");
                    let cause = error
                        .downcast_ref::<CaptureError>()
                        .map(|error| error.cause);
                    let error = match cause {
                        Some(CaptureFailure::PermissionDenied) => Error::PermissionDenied,
                        Some(CaptureFailure::Encoder) => Error::Encoder,
                        Some(CaptureFailure::CodecCompatibility) => Error::CodecCompatibility,
                        Some(CaptureFailure::Source) | None => Error::Capture,
                    };
                    self.pending = None;
                    publish(Event::Failed(error));
                }
            }
        }
        if let Some((video, audio)) = &mut self.active {
            if let Some(error) = video.take_capture_error() {
                eprintln!("screen capture: {error}");
                self.active = None;
                publish(Event::Failed(Error::Capture));
            } else if let Some(error) = audio.as_ref().and_then(|audio| audio.take_capture_error())
            {
                eprintln!("screen audio: {error}");
                *audio = None;
                self.next_sample = now;
                publish(Event::Failed(Error::Audio));
            }
        }
        if self.active.is_none() && self.pending.is_none() && self.last_reported != Outgoing::Idle {
            self.last_reported = Outgoing::Idle;
            publish(Event::Outgoing(Outgoing::Idle));
        }
        if self.active.is_none() && self.monitors.contains_key(own_id) {
            self.unwatch(own_id, connection, voice);
            publish(Event::MonitorStopped(own_id.to_owned()));
        }
        self.poll_player_errors(&mut publish);
        if now < self.next_sample {
            return;
        }
        self.next_sample = now + Duration::from_millis(500);
        if let Some((video, audio)) = &self.active
            && self.pending.is_none()
        {
            let totals = (
                audio
                    .as_ref()
                    .map_or(0, |capture| capture.dropped_packets()),
                connection.system_audio_rejected(),
            );
            let previous = self.previous_audio_drops.replace(totals).unwrap_or(totals);
            let state = Outgoing::Live {
                video: video.summary(),
                rates: video.rates(),
                capture_audio_drops: totals.0.saturating_sub(previous.0),
                network_audio_drops: totals.1.saturating_sub(previous.1),
                viewers: connection.sharing_output().2.feedback().viewers,
                audio: audio.is_some(),
            };
            if state != self.last_reported {
                self.last_reported = state;
                publish(Event::Outgoing(state));
            }
        }
        self.poll_monitors(connection, members, voice, settings, &mut publish);
        let pressure = self
            .active
            .as_ref()
            .map(|_| connection.sharing_output().2.sample());
        self.sample_streams(now, members, own_id, voice, pressure, &mut publish);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for peer in self.monitors.keys() {
            self.media.remove_frame(peer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{PreparedVideo, StreamPlayer};
    use campfire_application::{
        diagnostics::EncoderBackend,
        media_statistics::{SourceRates, VideoSummary},
        screen_share::{AudioCaptureStatus, CapturePreparation, CaptureStatus},
    };
    use std::{rc::Rc, sync::mpsc};

    struct Media;
    impl RoomMedia for Media {
        fn prepare_video(
            &self,
            _: ScreenSource,
            _: ShareQuality,
            _: &RoomConnection,
        ) -> VideoPreparation {
            unreachable!()
        }
        fn release_idle_encoders(&self) {}
        fn start_player(&self, _: &str) -> Box<dyn StreamPlayer> {
            unreachable!()
        }
        fn remove_frame(&self, _: &str) {}
    }

    struct Capture {
        _lifetime: Rc<()>,
    }
    impl CaptureStatus for Capture {
        fn take_capture_error(&self) -> Option<String> {
            None
        }
    }
    impl AudioCaptureStatus for Capture {
        fn dropped_packets(&self) -> u64 {
            0
        }
    }
    impl VideoCapture for Capture {
        fn rates(&self) -> SourceRates {
            unreachable!()
        }
        fn summary(&self) -> VideoSummary {
            unreachable!()
        }
        fn encoder_backend(&self) -> Option<EncoderBackend> {
            None
        }
    }

    struct Preparation(mpsc::Receiver<()>);
    impl CapturePreparation for Preparation {
        type Error = anyhow::Error;
        fn ready(&mut self) -> anyhow::Result<bool> {
            Ok(self.0.try_recv().is_ok())
        }
    }
    impl PreparedVideo for Preparation {
        fn activate(self: Box<Self>) -> Box<dyn VideoCapture> {
            panic!("a stopped preparation must never become live")
        }
    }

    fn active_capture(lifetime: &Rc<()>) -> ActiveCapture {
        let capture = || {
            Box::new(Capture {
                _lifetime: lifetime.clone(),
            })
        };
        (capture(), Some(capture()))
    }

    #[test]
    fn ending_a_call_stops_live_video_and_system_audio() {
        let mut sharing = Session::new(Box::new(Media));
        let lifetime = Rc::new(());
        sharing.active = Some(active_capture(&lifetime));
        assert_eq!(sharing.presence(), (true, true));
        assert_eq!(
            sharing.stop_for_call_end(),
            Some(Event::Outgoing(Outgoing::Idle))
        );
        assert_eq!(Rc::strong_count(&lifetime), 1);
        assert_eq!(sharing.presence(), (false, false));
        assert_eq!(sharing.stop_for_call_end(), None);
    }

    #[test]
    fn ending_a_call_cancels_both_initial_and_replacement_frames_even_if_ready() {
        for replacing in [false, true] {
            for already_ready in [false, true] {
                let mut sharing = Session::new(Box::new(Media));
                if replacing {
                    sharing.active = Some(active_capture(&Rc::new(())));
                }
                let (ready, frame) = mpsc::channel();
                let now = Instant::now();
                let mut pending = PendingShare::new(
                    VideoPreparation(Box::new(Preparation(frame))),
                    now + Duration::from_secs(45),
                );
                assert!(matches!(pending.poll(now), Readiness::Waiting));
                sharing.pending = Some((
                    PendingVideo::Preparing(pending),
                    preferences(&Settings::default()),
                    Some(Box::new(|| panic!("cancelled audio started"))),
                ));
                sharing.last_reported = Outgoing::Starting;
                if already_ready {
                    ready.send(()).unwrap();
                }
                assert_eq!(
                    sharing.stop_for_call_end(),
                    Some(Event::Outgoing(Outgoing::Idle))
                );
                assert!(
                    ready.send(()).is_err(),
                    "late readiness must have no receiver"
                );
                assert_eq!(sharing.last_reported, Outgoing::Idle);
                assert!(!sharing.busy_for_update());
                assert_eq!(sharing.presence(), (false, false));
            }
        }
    }

    #[test]
    fn restart_preserves_the_first_frame_until_the_actor_clears_previous_viewers() {
        let (sender, mut commands) = tokio::sync::mpsc::channel(1);
        let queue = campfire_networking::session::Queue(&sender);
        let mut sharing = Session::new(Box::new(Media));
        sharing.active = Some(active_capture(&Rc::new(())));
        assert!(sharing.publish_presence(&queue, Presence::default));
        assert_eq!(sharing.advertised, (true, true));
        assert_eq!(sharing.can_activate(), Ok(true), "continuous source change");
        sharing.stop();
        assert!(!sharing.publish_presence(&queue, || panic!("queue is full")));
        assert_eq!(sharing.advertised, (true, true));

        let (ready, frame) = mpsc::channel();
        ready.send(()).unwrap();
        let now = Instant::now();
        let mut pending = PendingVideo::start(
            ScreenSource::Display(None),
            EncoderMode::Automatic,
            sharing.can_activate().unwrap(),
            now,
            |_| VideoPreparation(Box::new(Preparation(frame))),
        );
        let mut poll = |sharing: &mut Session| {
            pending.poll(now, sharing.can_activate().unwrap(), |_| {
                panic!("automatic mode should have prepared its first frame immediately")
            })
        };
        assert!(matches!(poll(&mut sharing), Readiness::Waiting));
        assert!(matches!(commands.try_recv(), Ok(Command::Presence(_))));
        assert!(sharing.publish_presence(&queue, Presence::default));
        assert!(matches!(poll(&mut sharing), Readiness::Waiting));
        let Command::ShareStopped { presence, cleared } = commands.try_recv().unwrap() else {
            panic!("missing stop notification")
        };
        assert!(!presence.sharing && !presence.system_audio);
        assert!(matches!(poll(&mut sharing), Readiness::Waiting));
        cleared.send(()).unwrap();
        assert!(matches!(poll(&mut sharing), Readiness::Ready));
    }

    #[test]
    fn forced_hevc_waits_for_the_stop_receipt_only_on_restart_and_keeps_its_deadline() {
        let (sender, mut commands) = tokio::sync::mpsc::channel(1);
        let queue = campfire_networking::session::Queue(&sender);
        let mut sharing = Session::new(Box::new(Media));
        sharing.active = Some(active_capture(&Rc::new(())));
        sharing.advertised = (true, true);
        let source = ScreenSource::Window("next".into());
        let now = Instant::now();
        let replacement = PendingVideo::start(
            source.clone(),
            EncoderMode::HardwareHevc,
            sharing.can_activate().unwrap(),
            now,
            |_| VideoPreparation(Box::new(Preparation(mpsc::channel().1))),
        );
        assert!(matches!(replacement, PendingVideo::Preparing(_)));
        sharing.stop();
        let too_early = |_| -> VideoPreparation { panic!("old viewers still affect HEVC") };
        let mut restart = PendingVideo::start(
            source.clone(),
            EncoderMode::HardwareHevc,
            sharing.can_activate().unwrap(),
            now,
            too_early,
        );
        assert!(sharing.publish_presence(&queue, Presence::default));
        let Command::ShareStopped { cleared, .. } = commands.try_recv().unwrap() else {
            panic!("missing stop notification")
        };
        assert!(matches!(
            restart.poll(now, sharing.can_activate().unwrap(), too_early),
            Readiness::Waiting
        ));
        cleared.send(()).unwrap();
        let late = now + Duration::from_secs(44);
        let (_ready, frame) = mpsc::channel();
        assert!(matches!(
            restart.poll(late, sharing.can_activate().unwrap(), |actual| {
                assert_eq!(actual, source);
                VideoPreparation(Box::new(Preparation(frame)))
            }),
            Readiness::Waiting
        ));
        assert!(matches!(restart, PendingVideo::Preparing(_)));
        let deadline = now + Duration::from_secs(45);
        assert!(matches!(
            restart.poll(deadline, true, |_| panic!("prepared twice")),
            Readiness::TimedOut
        ));
        let mut expired =
            PendingVideo::start(source, EncoderMode::HardwareHevc, false, now, too_early);
        assert!(matches!(
            expired.poll(deadline, true, |_| panic!("late receipt started capture")),
            Readiness::TimedOut
        ));
    }

    #[test]
    fn a_closed_room_cancels_the_restart_before_or_after_enqueue() {
        for accepted in [false, true] {
            let (sender, commands) = tokio::sync::mpsc::channel(1);
            let queue = campfire_networking::session::Queue(&sender);
            let mut sharing = Session::new(Box::new(Media));
            sharing.advertised = (true, true);
            if accepted {
                assert!(sharing.publish_presence(&queue, Presence::default));
                assert_eq!(sharing.can_activate(), Ok(false));
            }
            drop(commands);
            if !accepted {
                assert!(!sharing.publish_presence(&queue, Presence::default));
            }
            assert_eq!(sharing.can_activate(), Err(Error::NotConnected));
        }
    }
}
