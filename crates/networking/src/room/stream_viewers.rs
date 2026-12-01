use super::Presence;
use campfire_application::media_statistics::{
    PlaybackSample, SendPressureSample, SourceRates, VideoDropCounts, ViewerSample,
    VoicePlayoutStatistics,
};
use iroh::EndpointId;

impl Presence {
    pub fn report_stream_pressure(&mut self, pressure: Option<SendPressureSample>) {
        self.stream_pressure = pressure.map(Into::into);
    }

    pub fn stream_pressure(&self) -> Option<SendPressureSample> {
        let pressure = self.stream_pressure.as_ref()?;
        Some(SendPressureSample {
            blocked_writes: pressure.blocked_writes,
            delay_samples: pressure.delay_samples,
            loss_samples: pressure.loss_samples,
        })
    }

    /// Replace the media report on the wire, including clearing values on unwatch.
    pub fn report_streams(
        &mut self,
        rates: Option<SourceRates>,
        serial: u64,
        reports: &[(EndpointId, ViewerSample)],
        voice: &[(EndpointId, VoicePlayoutStatistics, Option<u32>)],
    ) {
        self.stream_target_bps = rates.map(|r| r.target_bps);
        self.stream_encoded_bps = rates.map(|r| r.encoded_bps);
        self.stream_encoded_fps = rates.map(|r| r.encoded_fps);
        self.stream_captured_fps = rates.and_then(|r| r.captured_fps);
        self.stream_source_stages = rates.map(|r| r.stages);
        self.viewer_stream_samples = reports
            .iter()
            .take(super::MAX_VIEWER_STREAM_SAMPLES)
            .map(|(publisher, sample)| {
                let p = sample.playback;
                super::protocol::ViewerStreamSample {
                    publisher: *publisher,
                    received_fps: p.received_fps,
                    decoded_fps: p.decoded_fps,
                    presented_fps: p.presented_fps,
                    received_kbps: p.received_kbps,
                    rtt_ms: sample.connection.rtt_ms,
                    outbound_loss_basis_points: sample.connection.outbound_loss_basis_points,
                    route: sample.connection.route,
                    dropped: p.dropped.into(),
                    recent_presentation: p.recent,
                    screen_audio_playout: sample.audio,
                }
            })
            .collect();
        self.voice_link_samples = voice
            .iter()
            .take(super::MAX_VIEWER_STREAM_SAMPLES)
            .map(
                |&(speaker, playout, rtt_ms)| super::protocol::VoiceLinkSample {
                    speaker,
                    playout,
                    rtt_ms,
                },
            )
            .collect();
        self.media_sample_id = (!self.viewer_stream_samples.is_empty()
            || !self.voice_link_samples.is_empty())
        .then_some(serial);
    }

    pub fn source_rates(&self) -> Option<SourceRates> {
        Some(SourceRates {
            target_bps: self.stream_target_bps?,
            encoded_bps: self.stream_encoded_bps?,
            encoded_fps: self.stream_encoded_fps?,
            captured_fps: self.stream_captured_fps,
            stages: self.stream_source_stages.unwrap_or_default(),
        })
    }

    pub fn voice_report_serial(&self) -> Option<u64> {
        (!self.voice_link_samples.is_empty()).then_some(self.media_sample_id?)
    }

    pub fn voice_samples(
        &self,
    ) -> impl Iterator<Item = (EndpointId, VoicePlayoutStatistics, Option<u32>)> + '_ {
        self.voice_link_samples
            .iter()
            .map(|sample| (sample.speaker, sample.playout, sample.rtt_ms))
    }

    pub fn viewer_report(&self, publisher: EndpointId) -> Option<(u64, ViewerSample)> {
        let serial = self.media_sample_id?;
        let sample = self
            .viewer_stream_samples
            .iter()
            .find(|sample| sample.publisher == publisher)?;
        let d = sample.dropped;
        Some((
            serial,
            ViewerSample {
                connection: campfire_application::media_statistics::ViewerConnection {
                    rtt_ms: sample.rtt_ms,
                    outbound_loss_basis_points: sample.outbound_loss_basis_points,
                    route: sample.route,
                },
                playback: PlaybackSample {
                    received_fps: sample.received_fps,
                    decoded_fps: sample.decoded_fps,
                    presented_fps: sample.presented_fps,
                    received_kbps: sample.received_kbps,
                    dropped: VideoDropCounts {
                        queue_full: d.queue_full,
                        late: d.late,
                        waiting_keyframe: d.waiting_keyframe,
                        decode_errors: d.decode_errors,
                        before_present: d.before_present,
                    },
                    recent: sample.recent_presentation,
                },
                audio: sample.screen_audio_playout,
            },
        ))
    }

    pub(super) fn update_stream_viewers(
        &mut self,
        subscribers: impl Iterator<Item = EndpointId>,
    ) -> bool {
        let mut current = if self.sharing {
            subscribers.collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        current.sort_unstable();
        if self.stream_viewers == current {
            return false;
        }
        self.stream_viewers = current;
        true
    }

    pub(super) fn normalize_stream_viewers(&mut self, publisher: EndpointId) {
        self.viewer_stream_samples
            .truncate(super::MAX_VIEWER_STREAM_SAMPLES);
        self.viewer_stream_samples
            .retain(|sample| sample.publisher != publisher);
        self.voice_link_samples
            .truncate(super::MAX_VIEWER_STREAM_SAMPLES);
        self.voice_link_samples
            .retain(|sample| sample.speaker != publisher);
        if self.media_sample_id.is_none() {
            self.viewer_stream_samples.clear();
            self.voice_link_samples.clear();
        } else if self.viewer_stream_samples.is_empty() && self.voice_link_samples.is_empty() {
            self.media_sample_id = None;
        }
        if self.sharing {
            self.stream_viewers.retain(|viewer| *viewer != publisher);
            self.stream_viewers.sort_unstable();
            self.stream_viewers.dedup();
        } else {
            self.stream_viewers.clear();
        }
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests;

#[cfg(test)]
mod compatibility {
    use super::Presence;
    use campfire_application::media_statistics::MediaRoute;

    #[test]
    fn older_stream_reports_preserve_rates_without_fabricating_timing() {
        let publisher = iroh::SecretKey::generate().public();
        let mut old = serde_json::to_value(Presence::default()).unwrap();
        old["stream_encoded_fps"] = 55.into();
        old["stream_encoded_bps"] = 5_000_000.into();
        old["stream_target_bps"] = 8_000_000.into();
        old["media_sample_id"] = 5.into();
        old["viewer_stream_samples"] = serde_json::json!([{
            "publisher": publisher, "received_fps": 53, "presented_fps": 50, "decoded_fps": 53,
            "received_kbps": 4900, "rtt_ms": 9, "route": "direct"
        }]);
        let presence: Presence = serde_json::from_value(old).unwrap();
        let source = presence.source_rates().unwrap();
        assert_eq!(source.encoded_fps, 55);
        assert_eq!(source.captured_fps, None);
        let (serial, viewer) = presence.viewer_report(publisher).unwrap();
        assert_eq!(serial, 5);
        assert_eq!(viewer.playback.presented_fps, 50);
        assert_eq!(viewer.playback.recent, None);
        assert_eq!(viewer.audio, None);
        assert_eq!(viewer.connection.route, Some(MediaRoute::Direct));
        assert_eq!(viewer.connection.rtt_ms, Some(9));
    }
}
