//! Port and allowlisted fields for an anonymous session report.

use crate::{screen_share::EncoderMode, session::QueueUnavailable};
use serde::Serialize;
use std::{fmt, future::Future, path::PathBuf};

pub trait Workspace {
    /// Capture a session snapshot and save it outside the window and room workers.
    fn export_diagnostics(
        &mut self,
        loaded_messages_count: usize,
    ) -> impl Future<Output = Result<PathBuf, Error>> + Send + 'static;

    /// Open the folder containing the most recent successfully saved report.
    fn reveal_diagnostics(&mut self) -> impl Future<Output = Result<(), Error>> + Send + 'static;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Queue(QueueUnavailable),
    Busy,
    WorkerStopped,
    Save,
    Reveal,
    NoReport,
}

impl fmt::Display for Error {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Queue(error) => write!(output, "Could not queue diagnostics: {error}"),
            Self::Busy => output.write_str("A diagnostics operation is already pending"),
            Self::WorkerStopped => output.write_str("The diagnostics worker stopped"),
            Self::Save => output.write_str("Could not save diagnostics"),
            Self::Reveal => output.write_str("Could not open the diagnostics folder"),
            Self::NoReport => output.write_str("No diagnostics report has been saved"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Default, Serialize)]
pub struct Snapshot {
    pub session: SessionSnapshot,
    pub audio: AudioSnapshot,
    pub screen: ScreenSnapshot,
}

#[derive(Default, Serialize)]
pub struct SessionSnapshot {
    pub room_connected: bool,
    pub saved_rooms_count: usize,
    pub saved_friends_count: usize,
    pub online_friends_count: usize,
    pub room_members_count: usize,
    pub voice_members_count: usize,
    pub loaded_messages_count: usize,
    pub active_downloads_count: usize,
    pub video_players_count: usize,
}

#[derive(Default, Serialize)]
pub struct AudioSnapshot {
    pub voice_connected: bool,
    pub microphone_muted: bool,
    pub output_muted: bool,
    pub input_gain_percent: u16,
    pub custom_input_device: bool,
    pub custom_output_device: bool,
    pub push_to_talk: bool,
    pub voice_activation_effective: bool,
    pub activation_threshold_decibels: i16,
    pub activation_release_milliseconds: u16,
    pub local_microphone_check_active: bool,
}

#[derive(Default, Serialize)]
pub struct ScreenSnapshot {
    pub configured_encoder: EncoderMode,
    pub active_encoder: Option<EncoderBackend>,
    pub sharing: bool,
    pub system_audio_active: bool,
    pub configured_frames_per_second: u32,
    pub configured_megabits_per_second: Option<u32>,
    pub configured_minimum_mbps: u32,
}

/// Export only backend families, never driver descriptions or device names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EncoderBackend {
    MediaFoundation,
    OpenH264,
    Nvenc,
    Vaapi,
    V4l2,
}
