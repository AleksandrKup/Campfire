use crate::localization::tr;
use campfire_application::{
    capture_catalog::{ScreenSource, SourceLabel},
    devices::GraphicsAdapter,
    media_statistics::VideoSummary,
    screen_share::{
        AudioApplicationId, EncoderMode, Error, Event, Incoming, MuteChange, Outgoing, Preferences,
        Preview, Request, ScreenAudioSelection, ShareQuality, ShareResolution, StartRequest,
        Workspace,
    },
    session::{QueueUnavailable, SessionId},
};
use iced::widget::image;
use std::{collections::HashMap, fmt};

#[cfg(test)]
mod layout_tests;
mod view;
#[cfg(test)]
mod volume_tests;

#[derive(Clone, Copy)]
pub struct ScreenShareCopy {
    pub title: &'static str,
    pub refresh: &'static str,
    pub listing: &'static str,
    pub preview: &'static str,
    pub previewing: &'static str,
    pub start: &'static str,
    pub starting: &'static str,
    pub stop: &'static str,
    pub change_source: &'static str,
    pub change_title: &'static str,
    pub automatic_bitrate: &'static str,
    pub bitrate_limit: fn(u32) -> String,
    pub bitrate_floor: fn(u32) -> String,
    pub encoders: [&'static str; 4],
    pub audio: &'static str,
    pub audio_sources: [&'static str; 3],
    pub audio_application: &'static str,
    pub audio_refresh: &'static str,
    pub no_audio_applications: &'static str,
    pub remote: &'static str,
    pub monitor: &'static str,
    pub unmonitor: &'static str,
    pub muted: &'static str,
    pub unmuted: &'static str,
    pub volume: fn(u16) -> String,
    pub sent: fn(VideoSummary, usize) -> String,
    pub decoded: fn(VideoSummary) -> String,
    pub source_rates: fn(campfire_application::media_statistics::SourceRates) -> String,
    pub viewer_sample: fn(campfire_application::media_statistics::ViewerSample) -> String,
    pub audio_drops: fn(u64, u64) -> String,
    pub error: fn(Error) -> &'static str,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Open,
    Close,
    Refresh,
    ToggleRemoteStreams,
    ScanGraphicsAdapters,
    Select(SourceChoice),
    Rate(u32),
    Resolution(ShareResolution),
    Encoder(EncoderMode),
    AutomaticBitrate(bool),
    BitrateLimit(u32),
    BitrateFloor(u32),
    Audio(bool),
    AudioSource(ScreenAudioSelection),
    AudioWindow(SourceChoice),
    AudioApplication(ApplicationChoice),
    RefreshApplications,
    LocalPreview,
    RemotePreview(String),
    Start,
    Stop,
    Monitor(String, bool),
    EditVolume(String, u16),
    SaveVolume(String),
    Mute(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choice<Value, Label = String> {
    name: Label,
    value: Value,
}

impl<Value> fmt::Display for Choice<Value> {
    fn fmt(&self, label: &mut fmt::Formatter<'_>) -> fmt::Result {
        label.write_str(&self.name)
    }
}

impl<Value> fmt::Display for Choice<Value, SourceLabel> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.name {
            SourceLabel::SystemPicker => formatter.write_str(tr!(iced_share_system_picker)),
            SourceLabel::Display {
                index,
                width,
                height,
            } => formatter.write_str(&tr!(iced_share_display_label, index, width, height)),
            SourceLabel::Window(title) => formatter.write_str(&tr!(iced_share_window_label, title)),
            SourceLabel::AudioApplication {
                name: Some(name),
                process,
            } => {
                write!(formatter, "{name} · {process}")
            }
            SourceLabel::AudioApplication {
                name: None,
                process,
            } => formatter.write_str(&tr!(iced_share_process_label, process)),
        }
    }
}

type SourceChoice = Choice<ScreenSource, SourceLabel>;
type ApplicationChoice = Choice<AudioApplicationId, SourceLabel>;

pub(super) struct Panel {
    copy: ScreenShareCopy,
    dialog: bool,
    remote_streams_expanded: bool,
    listing: bool,
    previewing: bool,
    local_preview_available: bool,
    suspended_preview: Option<SessionId>,
    retry_preview_visibility: bool,
    preview: Option<image::Handle>,
    sources: Vec<SourceChoice>,
    windows: Vec<SourceChoice>,
    selected: Option<SourceChoice>,
    audio_window: Option<SourceChoice>,
    application_audio: bool,
    scanning_audio: bool,
    scanning_graphics: bool,
    graphics_adapters: Option<Result<Vec<GraphicsAdapter>, Error>>,
    audio_applications: Vec<ApplicationChoice>,
    audio_application: Option<ApplicationChoice>,
    quality: ShareQuality,
    manual_bitrate: u32,
    audio_enabled: bool,
    audio_source: ScreenAudioSelection,
    outgoing: Outgoing,
    viewer_reports: Vec<campfire_application::media_statistics::ViewerReport>,
    pending_control: bool,
    incoming: HashMap<String, Incoming>,
    volume_edits: HashMap<String, u16>,
    volume_saves: HashMap<String, std::time::Instant>,
    volume_session: Option<SessionId>,
    error: Option<Error>,
}

impl Panel {
    pub(super) fn new(copy: ScreenShareCopy, preferences: Preferences) -> Self {
        Self {
            copy,
            quality: preferences.quality,
            manual_bitrate: preferences.quality.bitrate_limit_mbps.unwrap_or(40),
            audio_enabled: preferences.audio_enabled,
            audio_source: preferences.audio_source,
            dialog: false,
            remote_streams_expanded: false,
            listing: false,
            previewing: false,
            local_preview_available: false,
            suspended_preview: None,
            retry_preview_visibility: false,
            preview: None,
            sources: Vec::new(),
            windows: Vec::new(),
            selected: None,
            audio_window: None,
            application_audio: false,
            scanning_audio: false,
            scanning_graphics: false,
            graphics_adapters: None,
            audio_applications: Vec::new(),
            audio_application: None,
            outgoing: Outgoing::Idle,
            viewer_reports: Vec::new(),
            pending_control: false,
            incoming: HashMap::new(),
            volume_edits: HashMap::new(),
            volume_saves: HashMap::new(),
            volume_session: None,
            error: None,
        }
    }

    pub(super) fn set_copy(&mut self, copy: ScreenShareCopy) {
        self.copy = copy;
    }

    pub(super) fn sync_local_preview(
        &mut self,
        session: Option<SessionId>,
        in_tray: bool,
        own_window: bool,
        workspace: &mut impl Workspace,
    ) {
        self.retry_preview_visibility = false;
        let Some(session) = session else {
            self.suspended_preview = None;
            return;
        };
        let visible = !in_tray || own_window;
        let was_visible = self.suspended_preview != Some(session);
        if visible == was_visible {
            return;
        }
        match workspace.screen_share(session, Request::LocalPreviewVisible(visible)) {
            Ok(()) => self.suspended_preview = (!visible).then_some(session),
            Err(Error::Queue(QueueUnavailable::Full)) => self.retry_preview_visibility = true,
            Err(_) => {}
        }
    }

    pub(super) fn needs_poll(&self) -> bool {
        self.retry_preview_visibility
            || !self.volume_saves.is_empty()
            || self.dialog
                && (self.listing
                    || self.previewing
                    || self.scanning_audio
                    || self.scanning_graphics)
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.dialog
    }

    pub(super) fn notice(&self) -> Option<&'static str> {
        self.error.filter(|_| !self.dialog).map(self.copy.error)
    }

    pub(super) fn dismiss_notice(&mut self) {
        if !self.dialog {
            self.error = None;
        }
    }

    pub(super) fn reset(&mut self) {
        self.previewing = false;
        self.preview = None;
        self.dialog = false;
        self.remote_streams_expanded = false;
        self.listing = false;
        self.scanning_audio = false;
        self.audio_application = None;
        self.audio_applications.clear();
        self.incoming.clear();
        self.volume_edits.clear();
        self.volume_saves.clear();
        self.volume_session = None;
        self.outgoing = Outgoing::Idle;
        self.viewer_reports.clear();
        self.pending_control = false;
        self.error = None;
    }

    pub(super) fn poll(&mut self, workspace: &mut impl Workspace) {
        self.flush_volumes(workspace, false);
        if self.scanning_graphics
            && let Some(result) = workspace.poll_graphics_adapters()
        {
            self.scanning_graphics = false;
            self.graphics_adapters = Some(result);
        }
        if self.scanning_audio
            && let Some(result) = workspace.poll_share_audio_applications()
        {
            self.scanning_audio = false;
            match result {
                Ok(applications) => {
                    self.audio_applications = applications
                        .into_iter()
                        .map(|(name, value)| ApplicationChoice { name, value })
                        .collect()
                }
                Err(error) => self.error = Some(error),
            }
        }
        if self.listing
            && let Some(result) = workspace.poll_share_sources()
        {
            self.listing = false;
            match result {
                Ok(sources) => {
                    self.sources = sources
                        .into_iter()
                        .map(|(name, value)| SourceChoice { name, value })
                        .collect();
                    self.windows = self
                        .sources
                        .iter()
                        .filter(|choice| matches!(choice.value, ScreenSource::Window(_)))
                        .cloned()
                        .collect();
                    let selected = self
                        .selected
                        .as_ref()
                        .and_then(|selected| {
                            self.sources
                                .iter()
                                .find(|choice| choice.value == selected.value)
                        })
                        .or_else(|| self.sources.first())
                        .cloned();
                    self.select(selected, workspace);
                    self.audio_window = self
                        .audio_window
                        .take()
                        .filter(|selected| self.windows.contains(selected));
                }
                Err(error) => self.error = Some(error),
            }
        }
        if self.previewing
            && let Some(result) = workspace.poll_share_preview()
        {
            self.previewing = false;
            match result {
                Ok(frame) => {
                    self.preview = Some(image::Handle::from_rgba(
                        frame.width,
                        frame.height,
                        frame.rgba,
                    ))
                }
                Err(error) => self.error = Some(error),
            }
        }
    }

    pub(super) fn apply(&mut self, event: Event) {
        match event {
            Event::Outgoing(outgoing) => {
                self.outgoing = outgoing;
                self.pending_control = false;
            }
            Event::ViewerReports(reports) => self.viewer_reports = reports,
            Event::Incoming(incoming) => {
                if self.volume_edits.get(&incoming.peer) == Some(&incoming.volume)
                    && !self.volume_saves.contains_key(&incoming.peer)
                {
                    self.volume_edits.remove(&incoming.peer);
                }
                self.incoming.insert(incoming.peer.clone(), incoming);
                self.clear_recovered_audio_error();
            }
            Event::MonitorStopped(peer) => {
                self.incoming.remove(&peer);
                self.volume_edits.remove(&peer);
                self.volume_saves.remove(&peer);
                self.clear_recovered_audio_error();
            }
            Event::MonitorFailed { error, .. } => self.monitor_error(error),
            Event::Failed(error) => {
                self.pending_control = false;
                self.error = Some(error);
            }
        }
    }

    fn clear_recovered_audio_error(&mut self) {
        if self.error == Some(Error::AudioPlayback)
            && self
                .incoming
                .values()
                .all(|stream| stream.local || stream.audio_available)
        {
            self.error = None;
        }
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        session: Option<SessionId>,
        workspace: &mut impl Workspace,
    ) {
        let Some(session) = session else { return };
        self.volume_session = Some(session);
        self.error = None;
        let result = match message {
            Message::Open | Message::Refresh => {
                self.application_audio = workspace.uses_audio_application_list();
                if matches!(message, Message::Open) {
                    self.dialog = true;
                    self.remote_streams_expanded = false;
                }
                self.ensure_audio_applications(workspace);
                workspace
                    .refresh_share_sources()
                    .map(|()| self.listing = true)
            }
            Message::ScanGraphicsAdapters => {
                match workspace.scan_graphics_adapters() {
                    Ok(()) => self.scanning_graphics = true,
                    Err(error) => self.graphics_adapters = Some(Err(error)),
                }
                Ok(())
            }
            Message::Close => {
                self.stop_preview(workspace);
                self.dialog = false;
                self.remote_streams_expanded = false;
                Ok(())
            }
            Message::ToggleRemoteStreams => {
                self.remote_streams_expanded = !self.remote_streams_expanded;
                Ok(())
            }
            Message::Select(source) => {
                self.select(Some(source), workspace);
                Ok(())
            }
            Message::Rate(rate) => {
                self.quality.frames_per_second = rate;
                Ok(())
            }
            Message::Resolution(resolution) => {
                self.quality.resolution = resolution;
                Ok(())
            }
            Message::Encoder(encoder) => {
                self.quality.encoder = encoder;
                Ok(())
            }
            Message::AutomaticBitrate(automatic) => {
                if !automatic {
                    self.manual_bitrate =
                        self.manual_bitrate.max(self.quality.minimum_bitrate_mbps);
                }
                self.quality.bitrate_limit_mbps = (!automatic).then_some(self.manual_bitrate);
                Ok(())
            }
            Message::BitrateLimit(limit) => {
                self.manual_bitrate = limit;
                self.quality.bitrate_limit_mbps = Some(limit);
                self.quality.minimum_bitrate_mbps = self.quality.minimum_bitrate_mbps.min(limit);
                Ok(())
            }
            Message::BitrateFloor(floor) => {
                self.quality.minimum_bitrate_mbps = floor;
                Ok(())
            }
            Message::Audio(enabled) => {
                self.audio_enabled = enabled;
                self.ensure_audio_applications(workspace);
                Ok(())
            }
            Message::AudioSource(source) => {
                self.audio_source = source;
                self.ensure_audio_applications(workspace);
                Ok(())
            }
            Message::AudioWindow(window) => {
                self.audio_window = Some(window);
                Ok(())
            }
            Message::AudioApplication(application) => {
                self.audio_application = Some(application);
                Ok(())
            }
            Message::RefreshApplications => {
                self.refresh_audio_applications(workspace);
                Ok(())
            }
            Message::LocalPreview => {
                let Some(choice) = &self.selected else { return };
                self.start_preview(Preview::Local(choice.value.clone()), workspace)
            }
            Message::RemotePreview(peer) => {
                self.start_preview(Preview::Remote { session, peer }, workspace)
            }
            Message::Start => {
                let Some(choice) = &self.selected else { return };
                let source = choice.value.clone();
                self.stop_preview(workspace);
                let audio_window =
                    self.audio_window
                        .as_ref()
                        .and_then(|choice| match &choice.value {
                            ScreenSource::Window(window) => Some(window.clone()),
                            ScreenSource::Display(_) => None,
                        });
                workspace
                    .screen_share(
                        session,
                        Request::Start(StartRequest {
                            source,
                            quality: self.quality,
                            audio: self.audio_enabled.then_some(self.audio_source),
                            audio_window,
                            audio_application: self
                                .audio_application
                                .as_ref()
                                .map(|choice| choice.value),
                        }),
                    )
                    .map(|()| {
                        self.pending_control = true;
                        self.dialog = false;
                    })
            }
            Message::Stop => workspace
                .screen_share(session, Request::Stop)
                .map(|()| self.pending_control = true),
            Message::Monitor(peer, enabled) => {
                let save = if enabled || !self.volume_saves.contains_key(&peer) {
                    Ok(())
                } else {
                    self.save_volume(&peer, session, workspace)
                };
                save.and_then(|()| {
                    workspace.screen_share(session, Request::Monitor { peer, enabled })
                })
            }
            Message::EditVolume(peer, volume) => {
                let volume = volume.min(200);
                self.volume_edits.insert(peer.clone(), volume);
                self.volume_saves.insert(
                    peer.clone(),
                    std::time::Instant::now() + std::time::Duration::from_millis(150),
                );
                workspace.screen_share(session, Request::PreviewVolume { peer, volume })
            }
            Message::SaveVolume(peer) => self.save_volume(&peer, session, workspace),
            Message::Mute(peer) => {
                let Some(stream) = self.incoming.get(&peer) else {
                    return;
                };
                let volume = self
                    .volume_edits
                    .get(&peer)
                    .copied()
                    .unwrap_or(stream.volume);
                workspace
                    .screen_share(
                        session,
                        Request::SetVolume {
                            peer: peer.clone(),
                            volume,
                            mute: MuteChange::Toggle,
                        },
                    )
                    .map(|()| {
                        self.volume_saves.remove(&peer);
                    })
            }
        };
        if let Err(error) = result {
            self.error = Some(error);
        }
    }

    pub(super) fn prepare_call_end(&mut self, workspace: &mut impl Workspace) {
        self.flush_volumes(workspace, true);
        if self.dialog {
            self.dialog = false;
            self.stop_preview(workspace);
        }
    }

    pub(super) fn has_pending_volume_save(&self) -> bool {
        !self.volume_saves.is_empty()
    }

    pub(super) fn flush_volumes(&mut self, workspace: &mut impl Workspace, force: bool) {
        let now = std::time::Instant::now();
        let peers: Vec<_> = self
            .volume_saves
            .iter()
            .filter(|(_, deadline)| force || **deadline <= now)
            .map(|(peer, _)| peer.clone())
            .collect();
        for peer in peers {
            self.update(Message::SaveVolume(peer), self.volume_session, workspace);
        }
    }

    fn save_volume(
        &mut self,
        peer: &str,
        session: SessionId,
        workspace: &mut impl Workspace,
    ) -> Result<(), Error> {
        let Some(volume) = self.volume_edits.get(peer).copied() else {
            self.volume_saves.remove(peer);
            return Ok(());
        };
        if !self.incoming.contains_key(peer) {
            self.volume_saves.remove(peer);
            return Ok(());
        }
        let result = workspace.screen_share(
            session,
            Request::SetVolume {
                peer: peer.to_owned(),
                volume,
                mute: MuteChange::Keep,
            },
        );
        if result == Err(Error::Queue(QueueUnavailable::Full)) {
            self.volume_saves.insert(
                peer.to_owned(),
                std::time::Instant::now() + std::time::Duration::from_millis(150),
            );
        } else {
            // A closed worker or permanent failure cannot recover by polling. The
            // caller presents this error, but shutdown must not wait on it forever.
            self.volume_saves.remove(peer);
        }
        result
    }

    pub(super) fn has_watchers(&self) -> bool {
        !self.incoming.is_empty()
    }

    pub(super) fn is_watching(&self, peer: &str) -> bool {
        self.incoming.contains_key(peer)
    }

    pub(super) fn monitor_error(&mut self, error: Error) {
        self.error = Some(error);
    }

    fn uses_audio_applications(&self) -> bool {
        self.audio_enabled
            && self.audio_source == ScreenAudioSelection::OtherWindow
            && self.application_audio
    }

    fn ensure_audio_applications(&mut self, workspace: &mut impl Workspace) {
        if self.uses_audio_applications() && self.audio_applications.is_empty() {
            self.refresh_audio_applications(workspace);
        }
    }

    fn refresh_audio_applications(&mut self, workspace: &mut impl Workspace) {
        if self.scanning_audio {
            return;
        }
        self.audio_applications.clear();
        self.audio_application = None;
        match workspace.refresh_share_audio_applications() {
            Ok(()) => self.scanning_audio = true,
            Err(error) => self.error = Some(error),
        }
    }

    fn select(&mut self, source: Option<SourceChoice>, workspace: &mut impl Workspace) {
        if source != self.selected {
            self.stop_preview(workspace);
            self.selected = source;
        }
        self.local_preview_available = self
            .selected
            .as_ref()
            .is_some_and(|source| workspace.supports_share_preview(&source.value));
    }

    fn stop_preview(&mut self, workspace: &mut impl Workspace) {
        workspace.cancel_share_preview();
        self.preview = None;
        self.previewing = false;
    }

    fn start_preview(
        &mut self,
        preview: Preview,
        workspace: &mut impl Workspace,
    ) -> Result<(), Error> {
        self.stop_preview(workspace);
        workspace.request_share_preview(preview)?;
        self.previewing = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::select;

    #[test]
    fn existing_sources_use_the_active_language_without_renaming_native_titles() {
        let screen = Choice {
            name: SourceLabel::Display {
                index: 2,
                width: 3840,
                height: 2160,
            },
            value: ScreenSource::Display(Some("HDMI-2".into())),
        };
        let window = Choice {
            name: SourceLabel::Window("Мой документ".into()),
            value: ScreenSource::Window("42".into()),
        };

        select("ru");
        assert_eq!(screen.to_string(), "Экран 2 · 3840×2160");
        assert_eq!(window.to_string(), "Окно: Мой документ");
        select("en");
        assert_eq!(screen.to_string(), "Screen 2 · 3840×2160");
        assert_eq!(window.to_string(), "Window: Мой документ");
    }
}
