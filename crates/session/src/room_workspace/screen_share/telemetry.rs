//! Sample at a fixed cadence, independently of UI redraws and room polling.
use super::Session;
use campfire_application::{
    media_statistics::{
        SendPressureSample, SourceRates, VideoDropCounts, ViewerReport, ViewerSample,
        VoicePlayoutStatistics,
    },
    screen_share::Event,
};
use campfire_networking::{
    identity::EndpointId,
    room::{MAX_VIEWER_STREAM_SAMPLES, Member, Presence},
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Telemetry {
    pub(super) connections:
        HashMap<String, campfire_networking::connection_status::ConnectionStatus>,
    last_sample: Option<Instant>,
    serial: u64,
    dirty: bool,
    source: Option<SourceRates>,
    pressure: Option<SendPressureSample>,
    reports: Vec<(EndpointId, ViewerSample)>,
    voice_links: Vec<(EndpointId, VoicePlayoutStatistics, Option<u32>)>,
    received: HashMap<EndpointId, ReceivedViewerSample>,
    displayed: Vec<ViewerReport>,
}

struct ReceivedViewerSample {
    serial: u64,
    observed_at: Instant,
    raw: ViewerSample,
    displayed: ViewerSample,
}

impl ReceivedViewerSample {
    fn new(serial: u64, now: Instant, raw: ViewerSample, previous: ViewerSample) -> Self {
        let mut displayed = raw;
        displayed.audio = raw
            .audio
            .map(|audio| audio.since(previous.audio.unwrap_or(audio)));
        Self {
            serial,
            observed_at: now,
            raw,
            displayed,
        }
    }
}

impl Session {
    pub(in super::super) fn connections(
        &self,
    ) -> &HashMap<String, campfire_networking::connection_status::ConnectionStatus> {
        &self.telemetry.connections
    }

    pub(in super::super) fn voice_links(
        &self,
    ) -> &[(EndpointId, VoicePlayoutStatistics, Option<u32>)] {
        &self.telemetry.voice_links
    }

    pub(in super::super) fn set_connections(
        &mut self,
        status: HashMap<String, campfire_networking::connection_status::ConnectionStatus>,
    ) {
        self.telemetry.connections = status;
    }

    pub(in super::super) fn telemetry_pending(&self) -> bool {
        self.telemetry.dirty
    }

    pub(in super::super) fn outgoing_quality(
        &self,
    ) -> Option<(Option<SourceRates>, Option<SendPressureSample>)> {
        self.active.as_ref()?;
        Some((self.telemetry.source, self.telemetry.pressure))
    }
    pub(in super::super) fn telemetry_sent(&mut self) {
        self.telemetry.dirty = false;
    }

    pub(in super::super) fn fill_media_report(&self, presence: &mut Presence) {
        presence.report_streams(
            self.telemetry.source.filter(|_| self.active.is_some()),
            self.telemetry.serial,
            &self.telemetry.reports,
            &self.telemetry.voice_links,
        );
        presence.report_stream_pressure(self.telemetry.pressure.filter(|_| self.active.is_some()));
    }

    pub(super) fn sample_streams(
        &mut self,
        now: Instant,
        members: &[Member],
        own_id: &str,
        voice: &super::WorkspaceVoice,
        pressure: Option<SendPressureSample>,
        publish: &mut impl FnMut(Event),
    ) {
        let state = &mut self.telemetry;
        let in_voice = voice.state().channel.is_some();
        if !in_voice
            && state.voice_links.is_empty()
            && self.active.is_none()
            && self.monitors.is_empty()
            && state.source.is_none()
            && state.pressure.is_none()
            && state.reports.is_empty()
            && state.displayed.is_empty()
        {
            return;
        }
        if state
            .last_sample
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
        {
            return;
        }
        state.last_sample = Some(now);
        let had_reports = !state.reports.is_empty() || !state.voice_links.is_empty();
        state.voice_links.clear();
        if in_voice && let Some(playout) = voice.playout_statistics(now) {
            state.voice_links.extend(
                playout
                    .into_iter()
                    .filter_map(|(peer, stats)| {
                        let speaker = peer.parse().ok()?;
                        let rtt_ms = state
                            .connections
                            .get(&peer)
                            .and_then(|status| status.viewer_connection(now).rtt_ms);
                        Some((speaker, stats, rtt_ms))
                    })
                    .take(MAX_VIEWER_STREAM_SAMPLES),
            );
        }
        state.reports.clear();
        for stream in self
            .monitors
            .values_mut()
            .filter(|stream| !stream.local)
            .take(MAX_VIEWER_STREAM_SAMPLES)
        {
            let mut sample = stream.diagnostics();
            let total = sample.playback.dropped;
            sample.playback.dropped = stream
                .previous_drops
                .replace(total)
                .map_or_else(VideoDropCounts::default, |old| total.since(old));
            state.reports.push((stream.peer_id, sample));
        }
        let source = self.active.as_ref().map(|(capture, _)| capture.rates());
        if source != state.source
            || pressure != state.pressure
            || had_reports
            || !state.reports.is_empty()
            || !state.voice_links.is_empty()
        {
            state.source = source;
            state.pressure = pressure;
            state.serial = state.serial.wrapping_add(1);
            state.dirty = true;
        }
        if state.source.is_none() {
            state.received.clear();
            if !state.displayed.is_empty() {
                state.displayed.clear();
                publish(Event::ViewerReports(Vec::new()));
            }
            return;
        }
        let Ok(publisher) = own_id.parse() else {
            return;
        };
        let mut reports = Vec::new();
        state
            .received
            .retain(|id, _| members.iter().any(|m| m.address.id == *id));
        for member in members {
            let id = member.address.id;
            let Some((serial, sample)) = member.presence.viewer_report(publisher) else {
                state.received.remove(&id);
                continue;
            };
            let seen = state
                .received
                .entry(id)
                .or_insert_with(|| ReceivedViewerSample::new(serial, now, sample, sample));
            if seen.serial != serial {
                let fresh = now.duration_since(seen.observed_at) < Duration::from_secs(4);
                let previous = if fresh { seen.raw } else { sample };
                *seen = ReceivedViewerSample::new(serial, now, sample, previous);
            }
            if now.duration_since(seen.observed_at) < Duration::from_secs(4) {
                reports.push(ViewerReport {
                    viewer: member.name.clone(),
                    sample: seen.displayed,
                });
            }
        }
        if state.displayed != reports {
            state.displayed.clone_from(&reports);
            publish(Event::ViewerReports(reports));
        }
    }
}
