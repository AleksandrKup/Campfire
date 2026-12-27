use super::*;
use campfire_application::{
    capture_catalog::{PreviewFrame, SourceList},
    media_statistics::{PlaybackSample, VideoDropCounts, ViewerConnection, ViewerSample},
    profile::Language,
    session::QueueUnavailable,
};
use iced::{
    Event as InputEvent, Font, Rectangle, Size,
    advanced::{Layout, Shell, clipboard, layout, widget::Tree},
    keyboard::{self, Key, Modifiers, key},
    mouse,
};

#[derive(Default)]
struct RecordingWorkspace {
    requests: Vec<Request>,
    save_error: Option<Error>,
    save_attempts: usize,
    block_preview: bool,
}

impl Workspace for RecordingWorkspace {
    fn refresh_share_sources(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn poll_share_sources(&mut self) -> Option<Result<SourceList<ScreenSource>, Error>> {
        None
    }
    fn scan_graphics_adapters(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn poll_graphics_adapters(&mut self) -> Option<Result<Vec<GraphicsAdapter>, Error>> {
        None
    }
    fn supports_share_preview(&self, _: &ScreenSource) -> bool {
        false
    }
    fn request_share_preview(&mut self, _: Preview) -> Result<(), Error> {
        Ok(())
    }
    fn poll_share_preview(&mut self) -> Option<Result<PreviewFrame, Error>> {
        None
    }
    fn cancel_share_preview(&mut self) {}
    fn uses_audio_application_list(&self) -> bool {
        false
    }
    fn refresh_share_audio_applications(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn poll_share_audio_applications(
        &mut self,
    ) -> Option<Result<SourceList<AudioApplicationId>, Error>> {
        None
    }
    fn screen_share(&mut self, _: SessionId, request: Request) -> Result<(), Error> {
        if self.block_preview && matches!(request, Request::LocalPreviewVisible(_)) {
            return Err(Error::Queue(QueueUnavailable::Full));
        }
        if matches!(request, Request::SetVolume { .. }) {
            self.save_attempts += 1;
            if let Some(error) = self.save_error {
                return Err(error);
            }
        }
        self.requests.push(request);
        Ok(())
    }
}

fn panel() -> Panel {
    let copy = crate::localization::main_window_copy(Language::English).screen_share;
    let mut panel = Panel::new(
        copy,
        Preferences {
            quality: ShareQuality {
                encoder: EncoderMode::default(),
                resolution: ShareResolution::Original,
                frames_per_second: 60,
                minimum_bitrate_mbps: 0,
                bitrate_limit_mbps: None,
            },
            audio_enabled: true,
            audio_source: ScreenAudioSelection::FollowVideo,
        },
    );
    panel.apply(Event::Incoming(Incoming {
        peer: "friend".into(),
        local: false,
        volume: 100,
        muted: false,
        audio_available: true,
        decoded: VideoSummary {
            width: 1920,
            height: 1080,
            frames_per_second: 60,
            bits_per_second: 0,
        },
        source: None,
        diagnostics: ViewerSample {
            playback: PlaybackSample {
                received_fps: 60,
                decoded_fps: 60,
                presented_fps: 60,
                received_kbps: 0,
                dropped: VideoDropCounts::default(),
                recent: None,
            },
            connection: ViewerConnection {
                rtt_ms: None,
                outbound_loss_basis_points: None,
                route: None,
            },
            audio: None,
        },
    }));
    panel
}

fn slider_events(panel: &Panel, inputs: &[InputEvent]) -> Vec<Message> {
    let mut element = panel.stream_audio_controls("friend").unwrap();
    let renderer =
        iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
    let mut tree = Tree::new(element.as_widget());
    let node = element.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, Size::new(300.0, 100.0)),
    );
    let slider_bounds = node.children()[1].bounds();
    let cursor = mouse::Cursor::Available(slider_bounds.center());
    let mut messages = Vec::new();
    for event in inputs {
        element.as_widget_mut().update(
            &mut tree,
            event,
            Layout::new(&node),
            cursor,
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut messages),
            &Rectangle::with_size(node.size()),
        );
    }
    messages
}

#[test]
fn hiding_only_the_last_local_preview_suspends_work_and_restoring_retries() {
    let mut panel = panel();
    let mut workspace = RecordingWorkspace::default();
    let session = Some(SessionId::unique());
    panel.sync_local_preview(session, false, false, &mut workspace);
    panel.sync_local_preview(session, true, true, &mut workspace);
    assert!(workspace.requests.is_empty());
    panel.sync_local_preview(session, true, false, &mut workspace);
    panel.sync_local_preview(session, true, false, &mut workspace);
    workspace.block_preview = true;
    panel.sync_local_preview(session, false, false, &mut workspace);
    assert!(panel.needs_poll());
    workspace.block_preview = false;
    panel.sync_local_preview(session, false, false, &mut workspace);
    assert!(!panel.needs_poll());
    panel.sync_local_preview(session, true, false, &mut workspace);
    panel.sync_local_preview(session, true, true, &mut workspace);
    panel.sync_local_preview(session, true, false, &mut workspace);
    panel.sync_local_preview(Some(SessionId::unique()), true, false, &mut workspace);
    panel.sync_local_preview(None, false, false, &mut workspace);
    assert_eq!(panel.suspended_preview, None);
    assert!(matches!(
        workspace.requests.as_slice(),
        [
            Request::LocalPreviewVisible(false),
            Request::LocalPreviewVisible(true),
            Request::LocalPreviewVisible(false),
            Request::LocalPreviewVisible(true),
            Request::LocalPreviewVisible(false),
            Request::LocalPreviewVisible(false)
        ]
    ));
}

#[test]
fn switching_the_bitrate_mode_keeps_the_chosen_floor() {
    let mut panel = panel();
    let mut workspace = RecordingWorkspace::default();
    let session = Some(SessionId::unique());
    panel.update(Message::AutomaticBitrate(false), session, &mut workspace);
    panel.update(Message::BitrateLimit(40), session, &mut workspace);
    panel.update(Message::AutomaticBitrate(true), session, &mut workspace);
    for (floor, expected_max) in [(0, 40), (80, 80), (100, 100)] {
        panel.update(Message::BitrateFloor(floor), session, &mut workspace);
        panel.update(Message::AutomaticBitrate(false), session, &mut workspace);
        assert_eq!(panel.quality.minimum_bitrate_mbps, floor);
        assert_eq!(panel.quality.bitrate_limit_mbps, Some(expected_max));
        panel.update(Message::AutomaticBitrate(true), session, &mut workspace);
        assert_eq!(panel.quality.minimum_bitrate_mbps, floor);
        assert_eq!(panel.quality.bitrate_limit_mbps, None);
    }
}

#[test]
fn actual_slider_keyboard_and_control_wheel_preview_then_persist_without_release() {
    let arrow = Key::Named(key::Named::ArrowUp);
    for inputs in [
        vec![InputEvent::Keyboard(keyboard::Event::KeyPressed {
            key: arrow.clone(),
            modified_key: arrow,
            physical_key: key::Physical::Code(key::Code::ArrowUp),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        })],
        vec![
            InputEvent::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL)),
            InputEvent::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
            }),
        ],
    ] {
        let mut panel = panel();
        let events = slider_events(&panel, &inputs);
        assert!(matches!(events.as_slice(), [Message::EditVolume(peer, 101)] if peer == "friend"));
        let mut workspace = RecordingWorkspace::default();
        let session = Some(SessionId::unique());
        for event in events {
            panel.update(event, session, &mut workspace);
        }
        assert!(matches!(
            workspace.requests.as_slice(),
            [Request::PreviewVolume { volume: 101, .. }]
        ));
        assert!(panel.needs_poll());
        panel
            .volume_saves
            .insert("friend".into(), std::time::Instant::now());
        panel.poll(&mut workspace);
        assert!(matches!(
            workspace.requests.as_slice(),
            [
                Request::PreviewVolume { .. },
                Request::SetVolume {
                    volume: 101,
                    mute: MuteChange::Keep,
                    ..
                }
            ]
        ));
        assert!(!panel.needs_poll());
    }
}

#[test]
fn moving_volume_coalesces_persistence_and_full_queue_retries_latest_value() {
    let mut panel = panel();
    let mut workspace = RecordingWorkspace::default();
    let session = Some(SessionId::unique());
    for volume in [105, 150, 175] {
        panel.update(
            Message::EditVolume("friend".into(), volume),
            session,
            &mut workspace,
        );
    }
    assert_eq!(workspace.requests.len(), 3);
    assert!(
        workspace
            .requests
            .iter()
            .all(|request| matches!(request, Request::PreviewVolume { .. }))
    );
    workspace.save_error = Some(Error::Queue(QueueUnavailable::Full));
    panel.flush_volumes(&mut workspace, true);
    assert!(panel.volume_saves.contains_key("friend"));
    assert_eq!(panel.error, Some(Error::Queue(QueueUnavailable::Full)));
    workspace.save_error = None;
    panel.flush_volumes(&mut workspace, true);
    panel.flush_volumes(&mut workspace, true);
    assert_eq!(workspace.requests.len(), 4);
    assert!(matches!(
        workspace.requests.last(),
        Some(Request::SetVolume { volume: 175, .. })
    ));
    assert!(panel.volume_saves.is_empty());
}

#[test]
fn mute_uses_latest_preview_even_before_the_worker_snapshot_arrives() {
    let mut panel = panel();
    let mut workspace = RecordingWorkspace::default();
    let session = Some(SessionId::unique());
    panel.update(
        Message::EditVolume("friend".into(), 185),
        session,
        &mut workspace,
    );
    panel.update(Message::Mute("friend".into()), session, &mut workspace);
    assert!(matches!(
        workspace.requests.last(),
        Some(Request::SetVolume {
            volume: 185,
            mute: MuteChange::Toggle,
            ..
        })
    ));
    assert!(panel.volume_saves.is_empty());
}

#[test]
fn two_mute_clicks_and_a_slider_save_use_worker_order_before_any_snapshot() {
    for initial in [false, true] {
        let mut panel = panel();
        panel.incoming.get_mut("friend").unwrap().muted = initial;
        let mut workspace = RecordingWorkspace::default();
        let session = Some(SessionId::unique());
        for action in [
            Message::Mute("friend".into()),
            Message::EditVolume("friend".into(), 135),
            Message::SaveVolume("friend".into()),
            Message::Mute("friend".into()),
        ] {
            panel.update(action, session, &mut workspace);
        }
        let mut muted = initial;
        let mut saved = Vec::new();
        for request in workspace.requests {
            if let Request::SetVolume { peer, volume, mute } = request {
                assert_eq!(peer, "friend");
                muted = mute.apply(muted);
                saved.push((volume, muted));
            }
        }
        assert_eq!(saved, [(100, !initial), (135, !initial), (135, initial)]);
        assert!(!panel.has_pending_volume_save());
    }
}

#[test]
fn ending_a_call_does_not_require_a_second_queue_slot_or_a_monitor_ack() {
    for existing in [false, true] {
        let mut panel = panel();
        let mut late = panel.incoming["friend"].clone();
        late.peer = "other".into();
        if !existing {
            panel.apply(Event::MonitorStopped("friend".into()));
        }
        let mut workspace = RecordingWorkspace::default();
        panel.update(
            Message::Monitor("other".into(), true),
            Some(SessionId::unique()),
            &mut workspace,
        );
        panel.prepare_call_end(&mut workspace);
        // The worker handles StopMonitoring inside End, even if the UI has
        // not seen any Incoming yet. End needs only its own queue slot.
        assert!(matches!(
            workspace.requests.as_slice(),
            [Request::Monitor { peer, enabled: true }] if peer == "other"
        ));
        panel.apply(Event::Incoming(late));
        if existing {
            panel.apply(Event::MonitorStopped("friend".into()));
        }
        panel.apply(Event::MonitorStopped("other".into()));
        assert!(!panel.has_watchers());
    }
}

#[test]
fn terminal_volume_save_failure_removes_retry_and_does_not_block_exit() {
    for terminal in [
        Error::Queue(QueueUnavailable::Closed),
        Error::NotConnected,
        Error::Save,
    ] {
        let mut panel = panel();
        let mut workspace = RecordingWorkspace {
            save_error: Some(Error::Queue(QueueUnavailable::Full)),
            ..RecordingWorkspace::default()
        };
        panel.update(
            Message::EditVolume("friend".into(), 150),
            Some(SessionId::unique()),
            &mut workspace,
        );
        panel.flush_volumes(&mut workspace, true);
        assert!(panel.has_pending_volume_save());
        workspace.save_error = Some(terminal);
        panel.flush_volumes(&mut workspace, true);
        assert!(
            !panel.has_pending_volume_save(),
            "terminal errors must release the close_when_idle gate"
        );
        assert!(!panel.needs_poll());
        assert_eq!(panel.error, Some(terminal));
        assert_eq!(panel.notice(), Some((panel.copy.error)(terminal)));
        panel.flush_volumes(&mut workspace, true);
        panel.poll(&mut workspace);
        assert_eq!(
            workspace.save_attempts, 2,
            "the permanent failure must not be retried again"
        );
    }
}

#[test]
fn stopping_a_single_stream_saves_its_volume_first_and_preserves_failed_changes() {
    let mut panel = panel();
    let mut workspace = RecordingWorkspace::default();
    let session = Some(SessionId::unique());
    panel.update(
        Message::EditVolume("friend".into(), 75),
        session,
        &mut workspace,
    );
    workspace.save_error = Some(Error::Queue(QueueUnavailable::Full));
    panel.update(
        Message::Monitor("friend".into(), false),
        session,
        &mut workspace,
    );
    assert_eq!(workspace.requests.len(), 1);
    assert!(panel.volume_saves.contains_key("friend"));
    workspace.save_error = None;
    panel.update(
        Message::Monitor("friend".into(), false),
        session,
        &mut workspace,
    );
    assert!(matches!(
        workspace.requests.as_slice(),
        [
            Request::PreviewVolume { .. },
            Request::SetVolume { volume: 75, .. },
            Request::Monitor { enabled: false, .. },
        ]
    ));
}

#[test]
fn playback_error_clears_after_every_remote_stream_recovers_or_stops() {
    let mut panel = panel();
    let mut first = panel.incoming["friend"].clone();
    first.audio_available = false;
    let mut second = first.clone();
    second.peer = "other".into();
    let mut local = first.clone();
    local.peer = "self".into();
    local.local = true;
    panel.apply(Event::Incoming(first.clone()));
    panel.apply(Event::Incoming(second.clone()));
    panel.apply(Event::Incoming(local));
    panel.apply(Event::Failed(Error::AudioPlayback));
    first.audio_available = true;
    panel.apply(Event::Incoming(first));
    assert_eq!(
        panel.error,
        Some(Error::AudioPlayback),
        "the second remote stream is still waiting for its audio device"
    );
    second.audio_available = true;
    panel.apply(Event::Incoming(second.clone()));
    assert!(
        panel.error.is_none(),
        "local monitoring never attaches its own audio and must not prevent recovery"
    );

    second.audio_available = false;
    panel.apply(Event::Incoming(second));
    panel.apply(Event::Failed(Error::AudioPlayback));
    panel.apply(Event::MonitorStopped("other".into()));
    assert!(panel.error.is_none());

    panel.apply(Event::Failed(Error::Capture));
    panel.apply(Event::MonitorStopped("friend".into()));
    assert_eq!(
        panel.error,
        Some(Error::Capture),
        "audio recovery must not hide an unrelated failure"
    );
}
