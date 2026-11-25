//! Read-only video statistics exposed by capture and playback adapters.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSummary {
    pub width: u64,
    pub height: u64,
    pub frames_per_second: u64,
    pub bits_per_second: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoDropCounts {
    pub queue_full: u64,
    pub late: u64,
    pub waiting_keyframe: u64,
    pub decode_errors: u64,
    pub before_present: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackSample {
    pub received_fps: u16,
    pub decoded_fps: u16,
    pub presented_fps: u16,
    pub received_kbps: u32,
    pub dropped: VideoDropCounts,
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
