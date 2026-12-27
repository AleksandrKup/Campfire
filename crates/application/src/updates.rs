//! Signed portable updates. The session owns the schedule and serializes update jobs.
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    path::{Path, PathBuf},
};

pub const INTERVALS: [u16; 5] = [5, 15, 30, 60, 120];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct BackgroundChecks {
    pub enabled: bool,
    pub interval_minutes: u16,
}
impl Default for BackgroundChecks {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_minutes: 30,
        }
    }
}
impl BackgroundChecks {
    pub fn minutes(self) -> u16 {
        if INTERVALS.contains(&self.interval_minutes) {
            self.interval_minutes
        } else {
            Self::default().interval_minutes
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub startup: bool,
    pub background: BackgroundChecks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Windows,
    Portable,
    SystemPackage,
    Disabled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Busy,
    Current,
    WaitingForIdle,
    KeySaved,
    CheckFailed,
    DownloadFailed,
    InstallFailed,
    SaveFailed,
    InstallerStarted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub channel: Channel,
    pub preferences: Preferences,
    pub pinned: bool,
    pub available: Option<u64>,
    pub busy: bool,
    pub status: Status,
}

#[derive(Clone, Debug)]
pub enum Request {
    Save(Preferences),
    CheckAndInstall,
    InstallOffered(u64),
    Dismiss(u64),
    SelectLocal {
        key_filter: &'static str,
        manifest_filter: &'static str,
    },
}

/// A signed manifest captured at check time and verified again before the download.
pub struct Offer {
    pub sequence: u64,
    pub manifest: Vec<u8>,
}
pub type Failure = Box<dyn Error + Send + Sync>;

/// Nonblocking probe. True only while the launched updater is still awaiting
/// this instance's exit. A late restart must not close a recovered session.
pub type InstallerWaiting = Box<dyn FnMut() -> Result<bool, Failure> + Send>;

pub trait Backend: Send + Sync + 'static {
    fn channel(&self) -> Channel;
    fn publisher_pinned(&self) -> bool;
    fn pin(&self, key: &Path) -> Result<(), Failure>;
    fn check(&self, automatic: bool) -> Result<Option<Offer>, Failure>;
    fn download(&self, offer: &Offer) -> Result<PathBuf, Failure>;
    fn launch(&self, manifest: &Path) -> Result<InstallerWaiting, Failure>;
}
