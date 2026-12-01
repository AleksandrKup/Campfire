//! Read-only video statistics exposed by capture and playback adapters.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSummary {
    pub width: u64,
    pub height: u64,
    pub frames_per_second: u64,
    pub bits_per_second: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoDropCounts {
    pub queue_full: u64,
    pub late: u64,
    pub waiting_keyframe: u64,
    pub decode_errors: u64,
    pub before_present: u64,
}

impl VideoDropCounts {
    pub fn since(self, previous: Self) -> Self {
        Self {
            queue_full: self.queue_full.saturating_sub(previous.queue_full),
            late: self.late.saturating_sub(previous.late),
            waiting_keyframe: self
                .waiting_keyframe
                .saturating_sub(previous.waiting_keyframe),
            decode_errors: self.decode_errors.saturating_sub(previous.decode_errors),
            before_present: self.before_present.saturating_sub(previous.before_present),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackSample {
    pub received_fps: u16,
    pub decoded_fps: u16,
    pub presented_fps: u16,
    pub received_kbps: u32,
    pub dropped: VideoDropCounts,
    /// Absent when a remote viewer predates presentation timing reports.
    pub recent: Option<RecentPresentation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackDetails {
    pub summary: VideoSummary,
    pub received_fps: u64,
    pub decoded_fps: u64,
    pub presented_fps: u64,
    pub frames: u64,
    pub bytes: u64,
    pub dropped: VideoDropCounts,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceRates {
    pub target_bps: u64,
    pub encoded_bps: u64,
    pub encoded_fps: u64,
    /// Older publishers advertise only the encoder rate.
    pub captured_fps: Option<u64>,
    pub stages: SourceStages,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceDetails {
    pub summary: VideoSummary,
    pub encoder: Option<String>,
    pub target_bps: u64,
    pub bitrate_adjustment_unavailable: bool,
    pub frames: u64,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendPressureSample {
    pub blocked_writes: u64,
    pub delay_samples: u64,
    pub loss_samples: u64,
}

impl SendPressureSample {
    pub fn since(self, previous: Self) -> Self {
        Self {
            blocked_writes: self.blocked_writes.saturating_sub(previous.blocked_writes),
            delay_samples: self.delay_samples.saturating_sub(previous.delay_samples),
            loss_samples: self.loss_samples.saturating_sub(previous.loss_samples),
        }
    }
}

/// Statistics can refresh an elapsed rate window without exposing mutable counters.
pub trait VideoStatistics {
    fn summary(&self) -> VideoSummary;
    fn playback_drops(&self) -> VideoDropCounts;
    fn playback_sample(&self) -> PlaybackSample;
    fn playback_details(&self) -> PlaybackDetails;
    fn source_rates(&self) -> SourceRates;
    fn source_details(&self) -> SourceDetails;
    fn encoded_fps(&self) -> u64;
    fn encoder_name(&self) -> Option<String>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SourceStages {
    pub capture_wait_us: Option<u32>,
    pub encode_us: Option<u32>,
    pub enqueue_wait_us: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecentPresentation {
    pub replaced: u64,
    pub longest_gap_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ScreenAudioStatistics {
    pub underruns: u64,
    pub concealed_packets: u64,
    pub current_gap_ms: u64,
    pub last_recovery_ms: Option<u64>,
    pub longest_recovery_ms: Option<u64>,
    pub input_drops: u64,
    pub late_or_repeated_packets: u64,
}

impl ScreenAudioStatistics {
    pub fn since(self, previous: Self) -> Self {
        Self {
            underruns: self.underruns.saturating_sub(previous.underruns),
            concealed_packets: self
                .concealed_packets
                .saturating_sub(previous.concealed_packets),
            input_drops: self.input_drops.saturating_sub(previous.input_drops),
            late_or_repeated_packets: self
                .late_or_repeated_packets
                .saturating_sub(previous.late_or_repeated_packets),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaRoute {
    Direct,
    #[serde(other)]
    Unknown,
}

/// Network path measured by the viewer towards the publisher.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewerConnection {
    pub rtt_ms: Option<u32>,
    pub outbound_loss_basis_points: Option<u16>,
    pub route: Option<MediaRoute>,
}

/// A bounded sample of the receiver's decoder, presentation and system audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewerSample {
    pub playback: PlaybackSample,
    pub connection: ViewerConnection,
    pub audio: Option<ScreenAudioStatistics>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerReport {
    pub viewer: String,
    pub sample: ViewerSample,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VoicePlayoutStatistics {
    pub jitter_ms: u16,
    pub target_buffer_ms: u16,
    pub queued_ms: u16,
    pub late_packets: u64,
    pub concealed_frames: u64,
    pub trimmed_packets: u64,
}

impl VoicePlayoutStatistics {
    pub fn since(self, previous: Self) -> Self {
        Self {
            late_packets: self.late_packets.saturating_sub(previous.late_packets),
            concealed_frames: self
                .concealed_frames
                .saturating_sub(previous.concealed_frames),
            trimmed_packets: self
                .trimmed_packets
                .saturating_sub(previous.trimmed_packets),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_measurements_preserve_timing_and_ignore_counter_resets() {
        let old_audio = ScreenAudioStatistics {
            underruns: 120_000,
            concealed_packets: 160_000,
            input_drops: 18_000,
            ..Default::default()
        };
        let current_audio = ScreenAudioStatistics {
            underruns: 120_002,
            concealed_packets: 160_005,
            input_drops: 1,
            current_gap_ms: 60,
            last_recovery_ms: Some(31),
            ..old_audio
        };
        assert_eq!(
            current_audio.since(old_audio),
            ScreenAudioStatistics {
                underruns: 2,
                concealed_packets: 5,
                input_drops: 0,
                ..current_audio
            }
        );
        let old_voice = VoicePlayoutStatistics {
            late_packets: 125_000,
            concealed_frames: 80_000,
            trimmed_packets: 16_000,
            ..Default::default()
        };
        let current_voice = VoicePlayoutStatistics {
            late_packets: 125_001,
            concealed_frames: 80_002,
            trimmed_packets: 16_001,
            target_buffer_ms: 40,
            queued_ms: 46,
            ..old_voice
        };
        assert_eq!(
            current_voice.since(old_voice),
            VoicePlayoutStatistics {
                late_packets: 1,
                concealed_frames: 2,
                trimmed_packets: 1,
                ..current_voice
            }
        );
    }
}
