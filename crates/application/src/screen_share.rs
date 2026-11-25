//! Preparation of a replacement capture runs separately from active producers.

use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameDimensions {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareResolution {
    #[default]
    Original,
    QuadHd,
    FullHd,
    Hd,
}

impl ShareResolution {
    pub const OPTIONS: [Self; 4] = [Self::Original, Self::QuadHd, Self::FullHd, Self::Hd];

    pub fn maximum_size(self) -> Option<FrameDimensions> {
        let (width, height) = match self {
            Self::Original => return None,
            Self::QuadHd => (2560, 1440),
            Self::FullHd => (1920, 1080),
            Self::Hd => (1280, 720),
        };
        Some(FrameDimensions { width, height })
    }
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ShareQuality {
    pub encoder: EncoderMode,
    pub resolution: ShareResolution,
    pub frames_per_second: u32,
    #[serde(default)]
    pub minimum_bitrate_mbps: u32,
    #[serde(rename = "megabits_per_second")]
    pub bitrate_limit_mbps: Option<u32>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScreenAudioSelection {
    #[default]
    FollowVideo,
    AllApplications,
    OtherWindow,
}

impl ScreenAudioSelection {
    pub const ALL: [Self; 3] = [Self::FollowVideo, Self::AllApplications, Self::OtherWindow];
}

/// Read the next failure without blocking the GUI or accessing the worker queue.
pub trait CaptureStatus {
    fn take_capture_error(&self) -> Option<String>;
}

pub trait CapturePreparation {
    type Error;

    fn ready(&mut self) -> Result<bool, Self::Error>;
}

pub trait ShareTarget<Request> {
    type Preparation: CapturePreparation;

    fn prepare_share(&self, request: Request) -> Self::Preparation;
}

pub enum Readiness<Error> {
    Waiting,
    Ready,
    TimedOut,
    Failed(Error),
}

pub struct PendingShare<Preparation> {
    preparation: Preparation,
    deadline: Instant,
}

impl<Preparation: CapturePreparation> PendingShare<Preparation> {
    pub fn new(preparation: Preparation, deadline: Instant) -> Self {
        Self {
            preparation,
            deadline,
        }
    }

    pub fn poll(&mut self, now: Instant) -> Readiness<Preparation::Error> {
        match self.preparation.ready() {
            Ok(true) => Readiness::Ready,
            Ok(false) if now < self.deadline => Readiness::Waiting,
            Ok(false) => Readiness::TimedOut,
            Err(error) => Readiness::Failed(error),
        }
    }

    pub fn into_preparation(self) -> Preparation {
        self.preparation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Capture(Result<bool, &'static str>);

    impl CapturePreparation for Capture {
        type Error = &'static str;

        fn ready(&mut self) -> Result<bool, Self::Error> {
            self.0
        }
    }

    #[test]
    fn polling_distinguishes_waiting_timeout_and_preparation_errors() {
        let now = Instant::now();
        let deadline = now + Duration::from_secs(1);
        let mut waiting = PendingShare::new(Capture(Ok(false)), deadline);
        assert!(matches!(waiting.poll(now), Readiness::Waiting));
        assert!(matches!(waiting.poll(deadline), Readiness::TimedOut));
        let mut ready = PendingShare::new(Capture(Ok(true)), deadline);
        assert!(matches!(ready.poll(deadline), Readiness::Ready));
        let mut failed = PendingShare::new(Capture(Err("worker exited")), deadline);
        assert!(matches!(
            failed.poll(deadline),
            Readiness::Failed("worker exited")
        ));
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderMode {
    #[default]
    Hardware,
    Software,
}

impl EncoderMode {
    pub const ALL: [Self; 2] = [Self::Hardware, Self::Software];
}
