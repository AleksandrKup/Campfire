use super::{Controller, DesktopRoomWorkspace, Intent, WorkspaceVoice};
use crate::platform::{AudioStart, RoomMedia, VideoCapture, VideoPreparation};
use crate::profile_settings::{Settings, StreamVolume, persist_preferences};
use campfire_application::{
    room::RoomEvent,
    screen_share::{
        Error, Event, Outgoing, PendingShare, Preferences, Readiness, Request,
        ScreenAudioSelection, ShareQuality, StartRequest,
    },
    session::{CommandSink, SessionId},
};
use campfire_networking::{room::Command, session::RoomConnection};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

mod preview;
mod telemetry;
pub(super) use crate::platform::AudioApplicationsCompletion as ApplicationsCompletion;
pub(super) use preview::{PreviewJob, Requests};
pub(super) mod playback;
use playback::{Monitor, WatchedStream, is_sharing};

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
                sharing.stop();
                sharing.last_reported = Outgoing::Idle;
                self.output.send(RoomEvent::ScreenShare {
                    session: identity,
                    event: Event::Outgoing(Outgoing::Idle),
                });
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
                    if !is_sharing(&session.members, &peer) && !(local && sharing.active.is_some())
                    {
                        Err(Error::NotConnected)
                    } else {
                        sharing.watch(
                            &peer,
                            &session.connection,
                            &mut session.voice,
                            &self.settings,
                            local,
                        )
                    }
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
            Request::SetVolume {
                peer,
                volume,
                muted,
            } => {
                if let Some(stream) = sharing.monitors.get_mut(&peer) {
                    let volume = volume.min(200);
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

pub(super) struct Session {
    pending: Option<(
        PendingShare<VideoPreparation>,
        Preferences,
        Option<AudioStart>,
    )>,
    applied_preferences: Option<Preferences>,
    active: Option<ActiveCapture>,
    media: Box<dyn RoomMedia>,
    monitors: HashMap<String, WatchedStream>,

    telemetry: telemetry::Telemetry,
    pending_unwatch: Vec<String>,
    next_sample: Instant,
    last_reported: Outgoing,
    previous_audio_drops: Option<(u64, u64)>,
    pub(super) advertised: (bool, bool),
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

            telemetry: Default::default(),
            pending_unwatch: Vec::new(),
            next_sample: Instant::now(),
            last_reported: Outgoing::Idle,
            previous_audio_drops: None,
            advertised: (false, false),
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
    ) -> Option<Event> {
        if settings.hide_own_stream {
            return None;
        }
        Some(match self.watch(peer, connection, voice, settings, true) {
            Ok(()) => Event::Incoming(self.monitors.get(peer)?.snapshot(peer)),
            Err(error) => Event::Failed(error),
        })
    }
    pub(super) fn presence(&self) -> (bool, bool) {
        (
            self.active.is_some(),
            self.active
                .as_ref()
                .is_some_and(|(_, audio)| audio.is_some()),
        )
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
        let preparation = self
            .media
            .prepare_video(request.source, request.quality, connection);
        self.pending = Some((
            PendingShare::new(preparation, Instant::now() + Duration::from_secs(45)),
            preferences,
            audio,
        ));
    }

    fn stop(&mut self) {
        self.pending = None;
        self.active = None;
        self.media.release_idle_encoders();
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
            connection
                .try_send(Command::Watch {
                    peer: peer.clone(),
                    enabled: false,
                })
                .is_err()
        });
        if self.last_reported != Outgoing::Starting && self.pending.is_some() {
            self.last_reported = Outgoing::Starting;
            publish(Event::Outgoing(Outgoing::Starting));
        }
        if let Some((pending, _, _)) = &mut self.pending {
            match pending.poll(now) {
                Readiness::Waiting => {}
                Readiness::Ready => {
                    if let Some((pending, preferences, audio)) = self.pending.take() {
                        self.active = None;
                        if let Some(event) =
                            self.preview_own_stream(own_id, connection, voice, settings)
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
