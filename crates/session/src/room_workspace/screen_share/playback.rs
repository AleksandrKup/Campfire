use super::{Session, Settings, WorkspaceVoice};
use crate::platform::StreamPlayer;
use bytes::Bytes;
use campfire_application::{
    media_statistics::{SourceRates, VideoSummary, ViewerConnection, ViewerSample},
    screen_share::{Error, Event, Incoming, VideoPacketSink},
    session::CommandSink,
};
use campfire_networking::{room::Command, session::RoomConnection, video_wire::EncodedVideoPacket};
use std::{
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc::SyncSender,
    },
    time::{Duration, Instant},
};

impl Session {
    pub(super) fn watch(
        &mut self,
        peer: &str,
        connection: &RoomConnection,
        voice: &mut WorkspaceVoice,
        settings: &Settings,
        source: WatchSource,
    ) -> Result<(), Error> {
        let local = matches!(source, WatchSource::Local);
        if self.monitors.contains_key(peer) {
            return Ok(());
        }
        let peer_id = peer.parse().map_err(|_| Error::NotConnected)?;
        let player = self.media.start_player(peer);
        let monitor = Arc::new(Monitor::new(player.input()));
        let sink: Arc<dyn VideoPacketSink> = monitor.clone();
        let broadcast_id = source
            .register(connection.commands(), peer, |id| {
                if !local || !self.local_preview_suspended {
                    connection
                        .screen_delivery()
                        .watch(peer, Arc::downgrade(&sink), id);
                }
            })
            .inspect_err(|_| self.media.remove_frame(peer))?;
        self.pending_unwatch.retain(|previous| previous != peer);
        let config = settings.stream_volumes.get(peer);
        let mut stream = WatchedStream {
            peer_id,
            broadcast_id,
            player,
            monitor,
            reported: None,
            source: None,
            audio_statistics: None,
            connection: ViewerConnection::default(),
            previous_drops: None,
            last_diagnostics: None,
            volume: config.map_or(100, |value| {
                (value.volume.clamp(0.0, 2.0) * 100.0).round() as u16
            }),
            muted: config.is_some_and(|config| config.muted),
            audio: AudioAttachment::new(Instant::now()),
            local,
        };
        if !local {
            let gain = stream.gain();
            stream.audio.try_attach(Instant::now(), || {
                voice
                    .watch_screen_audio(peer, gain, connection, settings)
                    .is_ok()
            });
        }
        self.monitors.insert(peer.to_owned(), stream);
        if local && !self.local_preview_suspended {
            connection.sharing_output().2.set_local_preview(true);
        }
        self.next_sample = Instant::now();
        Ok(())
    }

    pub(super) fn set_local_preview_visible(
        &mut self,
        peer: &str,
        connection: &RoomConnection,
        visible: bool,
    ) {
        let suspended = !visible;
        if self.local_preview_suspended == suspended {
            return;
        }
        self.local_preview_suspended = suspended;
        let Some(stream) = self.monitors.get(peer).filter(|stream| stream.local) else {
            return;
        };
        if visible {
            // Install the decoder first. Restoring demand requests a keyframe.
            let sink: Arc<dyn VideoPacketSink> = stream.monitor.clone();
            connection
                .screen_delivery()
                .watch(peer, Arc::downgrade(&sink), None);
        } else {
            // Remote viewers can still need the encoder, even with no local view.
            connection.screen_delivery().unwatch(peer);
        }
        connection.sharing_output().2.set_local_preview(visible);
    }

    pub(super) fn unwatch(
        &mut self,
        peer: &str,
        connection: &RoomConnection,
        voice: &mut WorkspaceVoice,
    ) {
        if let Some(stream) = self.monitors.remove(peer) {
            connection.screen_delivery().unwatch(peer);
            self.media.remove_frame(peer);
            if stream.audio.attached {
                voice.unwatch_screen_audio(peer);
            }
            if stream.local {
                connection.sharing_output().2.set_local_preview(false);
            } else if connection
                .try_send(Command::Watch {
                    peer: peer.to_owned(),
                    enabled: false,
                })
                .is_err()
            {
                self.pending_unwatch.push(peer.to_owned());
            }
        }
    }

    pub(super) fn clear_monitors(
        &mut self,
        connection: &RoomConnection,
        voice: &mut WorkspaceVoice,
        mut stopped: impl FnMut(String),
    ) {
        while let Some(peer) = self.monitors.keys().next().cloned() {
            self.unwatch(&peer, connection, voice);
            stopped(peer);
        }
    }

    pub(super) fn poll_player_errors(&mut self, publish: &mut impl FnMut(Event)) {
        for stream in self.monitors.values() {
            if let Some(error) = stream.player.take_error() {
                if error.codec == Some(campfire_application::playback::StreamCodec::H265) {
                    self.hevc_failed = true;
                }
                eprintln!("screen player: {error}");
                publish(Event::Failed(Error::Capture));
            }
        }
    }

    /// A complete stop and restart can occur between two telemetry samples.
    /// Consume every room snapshot before a later one replaces it.
    pub(in crate::room_workspace) fn reconcile_remote_monitors(
        &mut self,
        connection: &RoomConnection,
        members: &[campfire_networking::room::Member],
        voice: &mut WorkspaceVoice,
        mut publish: impl FnMut(Event),
    ) {
        let stopped = stopped_remote_monitors(
            self.monitors
                .iter()
                .filter(|(_, stream)| !stream.local)
                .map(|(peer, stream)| (peer.as_str(), (stream.peer_id, stream.broadcast_id))),
            members,
        );
        for peer in stopped {
            self.unwatch(&peer, connection, voice);
            publish(Event::MonitorStopped(peer));
        }
    }

    pub(super) fn poll_monitors(
        &mut self,
        connection: &RoomConnection,
        members: &[campfire_networking::room::Member],
        voice: &mut WorkspaceVoice,
        settings: &Settings,
        publish: &mut impl FnMut(Event),
    ) {
        let now = Instant::now();
        for (peer, stream) in &mut self.monitors {
            if !stream.local {
                let gain = stream.gain();
                if stream.audio.try_attach(now, || {
                    voice
                        .watch_screen_audio(peer, gain, connection, settings)
                        .is_ok()
                }) {
                    // Audio availability must refresh even if the image is static.
                    stream.reported = None;
                }
                if stream.audio.take_error() {
                    publish(Event::Failed(Error::AudioPlayback));
                }
            }
            let frames = stream.monitor.frames.load(Relaxed);
            let decoded = stream.player.summary();
            stream.source = members
                .iter()
                .find(|m| m.address.id == stream.peer_id)
                .and_then(|m| m.presence.source_rates());
            stream.audio_statistics = voice.screen_audio_statistics(peer);
            stream.connection = self
                .telemetry
                .connections
                .get(peer)
                .map_or_else(ViewerConnection::default, |status| {
                    status.viewer_connection(now)
                });
            let raw = stream.diagnostics();
            let previous = stream.last_diagnostics.replace(raw).unwrap_or(raw);
            let mut diagnostics = raw;
            diagnostics.playback.dropped = raw.playback.dropped.since(previous.playback.dropped);
            diagnostics.audio = raw
                .audio
                .map(|audio| audio.since(previous.audio.unwrap_or(audio)));
            let fingerprint = (frames, decoded, stream.source, diagnostics);
            if stream.reported != Some(fingerprint) {
                stream.reported = Some(fingerprint);
                publish(Event::Incoming(stream.snapshot_with_summary(
                    peer,
                    decoded,
                    diagnostics,
                )));
            }
        }
    }
}

fn stopped_remote_monitors<'a>(
    mut watching: impl Iterator<
        Item = (
            &'a str,
            (campfire_networking::identity::EndpointId, Option<u64>),
        ),
    >,
    members: &[campfire_networking::room::Member],
) -> Vec<String> {
    let Some(first) = watching.next() else {
        return Vec::new();
    };
    let sharing: std::collections::HashSet<_> = members
        .iter()
        .filter(|member| member.presence.sharing)
        .map(|member| (member.address.id, member.presence.broadcast_id))
        .collect();
    std::iter::once(first)
        .chain(watching)
        .filter(|(_, id)| !sharing.contains(id))
        .map(|(peer, _)| peer.to_owned())
        .collect()
}

pub(super) enum WatchSource {
    Local,
    Remote(Option<u64>),
}

impl WatchSource {
    fn register(
        self,
        commands: &dyn CommandSink<Command>,
        peer: &str,
        mut attach: impl FnMut(Option<u64>),
    ) -> Result<Option<u64>, Error> {
        let Self::Remote(id) = self else {
            attach(None);
            return Ok(None);
        };
        // A replacement connection restores subscriptions directly from
        // screen delivery. Expose this one only after reserving the command.
        commands
            .try_send_with(&mut || {
                attach(id);
                Command::Watch {
                    peer: peer.to_owned(),
                    enabled: true,
                }
            })
            .map_err(Error::Queue)?;
        Ok(id)
    }

    pub(super) fn remote(
        members: &[campfire_networking::room::Member],
        peer: &str,
    ) -> Option<Self> {
        let peer = peer
            .parse::<campfire_networking::identity::EndpointId>()
            .ok()?;
        let publisher = members
            .iter()
            .find(|member| member.presence.sharing && member.address.id == peer)?;
        Some(Self::Remote(publisher.presence.broadcast_id))
    }
}

pub(super) struct WatchedStream {
    pub(super) peer_id: campfire_networking::identity::EndpointId,
    broadcast_id: Option<u64>,
    player: Box<dyn StreamPlayer>,
    pub(super) monitor: Arc<Monitor>,
    reported: Option<(u64, VideoSummary, Option<SourceRates>, ViewerSample)>,
    source: Option<SourceRates>,
    connection: ViewerConnection,
    audio_statistics: Option<campfire_application::media_statistics::ScreenAudioStatistics>,
    last_diagnostics: Option<ViewerSample>,
    pub(super) previous_drops: Option<campfire_application::media_statistics::VideoDropCounts>,
    pub(super) volume: u16,
    pub(super) muted: bool,
    audio: AudioAttachment,
    pub(super) local: bool,
}

impl WatchedStream {
    pub(super) fn gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            f32::from(self.volume) / 100.0
        }
    }

    pub(super) fn snapshot(&self, peer: &str) -> Incoming {
        let diagnostics = self.reported.map_or_else(
            || {
                let mut initial = self.diagnostics();
                initial.playback.dropped = Default::default();
                initial.audio = initial.audio.map(|audio| audio.since(audio));
                initial
            },
            |(_, _, _, diagnostics)| diagnostics,
        );
        self.snapshot_with_summary(peer, self.player.summary(), diagnostics)
    }

    pub(super) fn diagnostics(&self) -> ViewerSample {
        ViewerSample {
            playback: self.player.sample(),
            connection: self.connection,
            audio: self.audio_statistics,
        }
    }

    fn snapshot_with_summary(
        &self,
        peer: &str,
        decoded: VideoSummary,
        diagnostics: ViewerSample,
    ) -> Incoming {
        Incoming {
            decoded,
            diagnostics,
            source: self.source,
            peer: peer.to_owned(),
            local: self.local,
            volume: self.volume,
            muted: self.muted,
            audio_available: self.audio.attached,
        }
    }
}

/// A failed output device is retried without stopping video or spamming notices.
struct AudioAttachment {
    attached: bool,
    next_attempt: Instant,
    delay: Duration,
    failure_seen: bool,
    error_pending: bool,
}

impl AudioAttachment {
    fn new(now: Instant) -> Self {
        Self {
            attached: false,
            next_attempt: now,
            delay: Duration::from_secs(1),
            failure_seen: false,
            error_pending: false,
        }
    }

    fn try_attach(&mut self, now: Instant, attach: impl FnOnce() -> bool) -> bool {
        if self.attached || now < self.next_attempt {
            return false;
        }
        if attach() {
            self.attached = true;
            self.failure_seen = false;
            self.error_pending = false;
            self.delay = Duration::from_secs(1);
            true
        } else {
            self.error_pending |= !self.failure_seen;
            self.failure_seen = true;
            self.next_attempt = now + self.delay;
            self.delay = (self.delay * 2).min(Duration::from_secs(8));
            false
        }
    }

    fn take_error(&mut self) -> bool {
        std::mem::take(&mut self.error_pending)
    }
}

pub(in super::super) struct Monitor {
    decoder: Weak<dyn VideoPacketSink>,
    frames: AtomicU64,
    waiting: AtomicBool,
    preview: Mutex<Option<SyncSender<Bytes>>>,
}

impl Monitor {
    fn new(decoder: Weak<dyn VideoPacketSink>) -> Self {
        Self {
            decoder,
            frames: 0.into(),
            waiting: false.into(),
            preview: Mutex::new(None),
        }
    }

    pub(super) fn request(&self, response: SyncSender<Bytes>) {
        *self.preview.lock().unwrap() = Some(response);
        self.waiting.store(true, Relaxed);
    }

    pub(super) fn cancel(&self) {
        self.waiting.store(false, Relaxed);
        self.preview.lock().unwrap().take();
    }
}

impl VideoPacketSink for Monitor {
    fn submit(&self, packet: Bytes) -> bool {
        self.frames.fetch_add(1, Relaxed);
        if self.waiting.load(Relaxed)
            && EncodedVideoPacket::is_queue_keyframe(&packet)
            && let Some(preview) = self.preview.lock().unwrap().take()
        {
            self.waiting.store(false, Relaxed);
            let _ = preview.try_send(packet.clone());
        }
        self.decoder
            .upgrade()
            .is_some_and(|decoder| decoder.submit(packet))
    }
}

#[cfg(feature = "test-support")]
pub(in crate::room_workspace) mod tests {
    use super::*;
    use std::sync::mpsc;

    pub fn screen_audio_output_failure_retries_without_spam_and_recovers() {
        let now = Instant::now();
        let mut audio = AudioAttachment::new(now);
        let mut attempts = 0;
        assert!(!audio.try_attach(now, || {
            attempts += 1;
            false
        }));
        assert!(audio.take_error());
        for millisecond in 1..1000 {
            assert!(
                !audio.try_attach(now + Duration::from_millis(millisecond), || {
                    attempts += 1;
                    false
                })
            );
            assert!(!audio.take_error());
        }
        assert_eq!(
            attempts, 1,
            "normal polling must not reopen an unavailable device each frame"
        );
        assert!(!audio.try_attach(now + Duration::from_secs(1), || {
            attempts += 1;
            false
        }));
        assert!(
            !audio.take_error(),
            "same failure episode only produces one visible notice"
        );
        assert!(!audio.try_attach(now + Duration::from_secs(2), || {
            attempts += 1;
            true
        }));
        assert!(audio.try_attach(now + Duration::from_secs(3), || {
            attempts += 1;
            true
        }));
        assert!(audio.attached);
        assert_eq!(attempts, 3);
        assert!(!audio.try_attach(now + Duration::from_secs(100), || {
            panic!("a recovered stream must not be attached twice")
        }));
        assert!(!audio.take_error());

        let mut unavailable = AudioAttachment::new(now);
        let mut time = now;
        for _ in 0..10 {
            unavailable.try_attach(time, || false);
            assert!(unavailable.next_attempt.duration_since(time) <= Duration::from_secs(8));
            time = unavailable.next_attempt;
        }
    }

    struct Decoder(SyncSender<Bytes>);

    impl VideoPacketSink for Decoder {
        fn submit(&self, packet: Bytes) -> bool {
            let _ = self.0.try_send(packet);
            false
        }
    }

    pub fn restoring_a_hidden_preview_decodes_the_first_requested_keyframe(
        platform: crate::room_workspace::Platform,
        packet: Bytes,
    ) -> anyhow::Result<()> {
        use campfire_networking::room;
        let root = campfire_infrastructure::storage::test_fixture_root()
            .join(campfire_infrastructure::random_id());
        std::fs::create_dir_all(&root)?;
        let mut handle = room::start(root, "Preview".into(), None, true);
        let timeout = Duration::from_secs(8);
        let deadline = Instant::now() + timeout;
        let peer = loop {
            let event = handle
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
            if let room::Event::Ready { own_id, .. } = event {
                break own_id;
            }
        };
        let unclaimed = std::mem::replace(&mut handle.screen_events, mpsc::channel().1);
        let connection = RoomConnection::from(handle);
        let mut session = Session::new(platform.media.room_media());
        let mut voice = WorkspaceVoice::with_idle_state(
            Default::default(),
            platform.ui.talk_input(platform.copy.talk_shortcut_label()),
        );
        let (screen, _, pressure) = connection.sharing_output();
        let wait_for_picture = |stream: &WatchedStream| -> anyhow::Result<()> {
            let deadline = Instant::now() + timeout;
            loop {
                let picture = stream.player.summary();
                if picture.width > 0 && picture.height > 0 {
                    assert_eq!((picture.width, picture.height), (64, 64));
                    return Ok(());
                }
                anyhow::ensure!(
                    stream.player.take_error().is_none(),
                    "Preview decoder failed"
                );
                anyhow::ensure!(Instant::now() < deadline, "No decoded preview frame");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let settings = Settings::default();
        for (start_hidden, replace_hidden) in [(true, false), (false, false), (false, true)] {
            session.set_local_preview_visible(&peer, &connection, !start_hidden);
            session
                .watch(
                    &peer,
                    &connection,
                    &mut voice,
                    &settings,
                    WatchSource::Local,
                )
                .unwrap();
            let original = session.monitors[&peer].player.input();
            if replace_hidden {
                screen.try_send(packet.clone().into())?;
                wait_for_picture(&session.monitors[&peer])?;
                pressure.set_audience(1, false);
            }
            if !start_hidden {
                session.set_local_preview_visible(&peer, &connection, false);
            }
            if replace_hidden {
                let request = pressure.feedback().keyframe_request;
                let event =
                    session.preview_own_stream(&peer, &connection, &mut voice, &settings, true);
                assert!(
                    matches!(event, Some(Event::Incoming(stream)) if stream.decoded.width == 0)
                );
                assert_eq!(pressure.feedback().viewers, 1);
                assert_eq!(pressure.feedback().keyframe_request, request);
            }
            let before = pressure.feedback();
            assert!(!before.local_preview);
            screen.try_send(packet.clone().into())?;
            assert_eq!(
                unclaimed.recv_timeout(timeout)?,
                (peer.clone(), packet.clone())
            );

            let stream = &session.monitors[&peer];
            let hidden = stream.player.input();
            assert_eq!(original.ptr_eq(&hidden), !replace_hidden);
            assert_eq!(stream.monitor.frames.load(Relaxed), 0);
            let (response, preview) = mpsc::sync_channel(1);
            stream.monitor.request(response);
            session.set_local_preview_visible(&peer, &connection, true);
            let after = pressure.feedback();
            assert!(after.local_preview);
            assert_eq!(after.keyframe_request, before.keyframe_request + 1);
            screen.try_send(packet.clone().into())?;
            assert_eq!(preview.recv_timeout(timeout)?, packet);
            wait_for_picture(&session.monitors[&peer])?;
            session.set_local_preview_visible(&peer, &connection, true);
            assert!(hidden.ptr_eq(&session.monitors[&peer].player.input()));
            assert_eq!(pressure.feedback().keyframe_request, after.keyframe_request);
            assert_eq!(pressure.feedback().viewers, before.viewers);
            session.unwatch(&peer, &connection, &mut voice);
            assert!(!pressure.feedback().local_preview);
        }
        Ok(())
    }

    pub fn explicit_preview_and_live_decoder_share_the_same_packet_bytes() {
        let (sender, decoded) = mpsc::sync_channel(2);
        let decoder: Arc<dyn VideoPacketSink> = Arc::new(Decoder(sender));
        let monitor = Monitor::new(Arc::downgrade(&decoder));
        let packet = || {
            EncodedVideoPacket {
                codec: Default::default(),
                session: 1,
                sequence: 2,
                timestamp: 3,
                width: 3840,
                height: 2160,
                keyframe: true,
                payload: Bytes::from_static(&[0, 0, 1, 0x65]),
            }
            .pack()
            .unwrap()
        };
        let (response, preview) = mpsc::sync_channel(1);
        monitor.request(response);
        let frame = packet();
        let pointer = frame.as_ptr();
        assert!(!monitor.submit(frame));
        assert_eq!(decoded.try_recv().unwrap().as_ptr(), pointer);
        assert_eq!(preview.try_recv().unwrap().as_ptr(), pointer);
        assert!(!monitor.waiting.load(Relaxed));
        assert!(!monitor.submit(packet()));
        assert_eq!(monitor.frames.load(Relaxed), 2);
    }
}

#[cfg(test)]
#[test]
fn remote_monitor_is_visible_to_reconnect_only_after_reserving_its_command() {
    use campfire_application::session::QueueUnavailable;
    use campfire_networking::session::Queue;

    let (sender, mut commands) = tokio::sync::mpsc::channel(1);
    let queue = Queue(&sender);
    let remote = || WatchSource::Remote(Some(7));
    sender.try_send(Command::NetworkChanged).unwrap();
    for source in [WatchSource::Remote(None), remote()] {
        assert_eq!(
            source.register(&queue, "peer", |_| panic!("full queue exposed a monitor")),
            Err(Error::Queue(QueueUnavailable::Full))
        );
    }
    let mut preview = false;
    assert_eq!(
        WatchSource::Local.register(&queue, "own", |id| {
            assert_eq!(id, None);
            preview = true;
        }),
        Ok(None)
    );
    assert!(preview);
    assert!(matches!(commands.try_recv(), Ok(Command::NetworkChanged)));
    let mut registered = None;
    assert_eq!(
        remote().register(&queue, "peer", |id| {
            assert_eq!(sender.capacity(), 0);
            assert!(commands.try_recv().is_err());
            registered = id;
        }),
        Ok(Some(7))
    );
    assert_eq!(registered, Some(7));
    assert!(matches!(
        commands.try_recv(),
        Ok(Command::Watch { peer, enabled: true }) if peer == "peer"
    ));
    drop(commands);
    assert_eq!(
        remote().register(&queue, "peer", |_| panic!("closed queue exposed a monitor")),
        Err(Error::Queue(QueueUnavailable::Closed))
    );
}

#[cfg(test)]
#[test]
fn rapid_restart_or_departure_releases_only_the_previous_remote_monitor() {
    use campfire_networking::{
        identity::{EndpointAddr, SecretKey},
        room::Member,
    };
    let mut sender = Member {
        structured_calls: true,
        name: "One".into(),
        address: EndpointAddr::new(SecretKey::generate().public()),
        presence: Default::default(),
        contact: None,
    };
    sender.presence.sharing = true;
    let mut other = sender.clone();
    other.address = EndpointAddr::new(SecretKey::generate().public());
    let mut watching = std::collections::HashMap::from([
        ("first".to_owned(), sender.address.id),
        ("second".to_owned(), other.address.id),
    ]);
    // All three snapshots can arrive before the first 500 ms statistics tick.
    for sharing in [true, false, true] {
        sender.presence.sharing = sharing;
        for peer in stopped_remote_monitors(
            watching
                .iter()
                .map(|(name, id)| (name.as_str(), (*id, None))),
            &[sender.clone(), other.clone()],
        ) {
            assert!(watching.remove(&peer).is_some());
        }
    }
    assert!(watching.insert("first".into(), sender.address.id).is_none());
    assert_eq!(watching.len(), 2);
    // A replacement connection can deliver the new broadcast without an
    // intervening idle snapshot. Only the monitor for the previous ID stops.
    sender.presence.broadcast_id = Some(2);
    assert_eq!(
        stopped_remote_monitors(
            [
                ("old", (sender.address.id, Some(1))),
                ("current", (sender.address.id, Some(2)))
            ]
            .into_iter(),
            &[sender]
        ),
        ["old"]
    );
    assert_eq!(
        stopped_remote_monitors(
            watching
                .iter()
                .map(|(name, id)| (name.as_str(), (*id, None))),
            &[other]
        ),
        ["first"]
    );
}
