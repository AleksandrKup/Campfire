//! One portable update job at a time; installer startup passes back through the controller.
use super::{Controller, Settings};
use campfire_application::{
    history::HistoryWriteState,
    room::RoomEvent,
    updates::{
        Backend, Channel, Failure, InstallerWaiting, Offer, Preferences, Request, Snapshot, Status,
    },
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

enum Outcome {
    Checked(Option<Offer>),
    Prepared(PathBuf),
    Cancelled,
    Pinned,
    Launched(InstallerWaiting),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Background,
    Startup,
    Manual,
    Download,
    Local,
    Install,
}

struct PreparedInstall {
    path: PathBuf,
    automatic: bool,
}

pub(super) struct Updates {
    backend: Option<Arc<dyn Backend>>,
    job: Option<(Job, Receiver<Result<Outcome, Failure>>)>,
    startup_checked: bool,
    deadline: Option<Instant>,
    prepared: Option<PreparedInstall>,
    installer_waiting: Option<InstallerWaiting>,
    offered: Option<Arc<Offer>>,
    dismissed: Option<u64>,
    upload_pause: Option<campfire_networking::session::UploadPause>,
    pinned: bool,
    status: Status,
}

impl Updates {
    pub(super) fn new(backend: Option<Arc<dyn Backend>>) -> Self {
        let pinned = backend
            .as_ref()
            .is_some_and(|backend| backend.publisher_pinned());
        Self {
            backend,
            pinned,
            job: None,
            upload_pause: None,
            startup_checked: false,
            deadline: None,
            prepared: None,
            installer_waiting: None,
            offered: None,
            dismissed: None,
            status: Status::Idle,
        }
    }

    pub(super) fn installing(&self) -> bool {
        matches!(self.job, Some((Job::Install, _))) || self.installer_waiting.is_some()
    }

    fn poll_installer(&mut self) {
        let Some(waiting) = &mut self.installer_waiting else {
            return;
        };
        match waiting() {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => eprintln!("portable updater status: {error:#}"),
        }
        // If the main process is still here, the updater cannot have installed.
        self.installer_waiting = None;
        self.upload_pause = None;
        self.status = Status::InstallFailed;
    }

    fn background_due(
        &mut self,
        settings: campfire_application::updates::BackgroundChecks,
        internet: bool,
        now: Instant,
    ) -> bool {
        if !internet || !settings.enabled {
            self.deadline = None;
            return false;
        }
        let next = now + Duration::from_secs(u64::from(settings.minutes()) * 60);
        let deadline = self.deadline.get_or_insert(next);
        if now < *deadline || self.job.is_some() {
            return false;
        }
        *deadline = next;
        true
    }

    fn start(
        &mut self,
        job: Job,
        work: impl FnOnce(Arc<dyn Backend>) -> Result<Outcome, Failure> + Send + 'static,
    ) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        if self.job.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("portable-update".into())
            .spawn(move || {
                let result = work(backend);
                if let Err(error) = &result {
                    eprintln!("portable update: {error:#}");
                }
                let _ = sender.send(result);
            }) {
            Ok(_) => {
                self.job = Some((job, receiver));
                if job != Job::Background {
                    self.status = Status::Busy;
                }
            }
            Err(error) => {
                eprintln!("portable update worker: {error}");
                self.status = Status::CheckFailed;
            }
        }
    }
}

impl Controller {
    fn update_preferences(&self) -> Preferences {
        #[cfg(windows)]
        {
            Preferences {
                startup: self.settings.check_github_updates_at_startup,
                background: self.settings.github_update_checks,
            }
        }
        #[cfg(not(windows))]
        {
            Preferences::default()
        }
    }
    pub(super) fn publish_updates(&self) {
        self.output.send(RoomEvent::Updates(Snapshot {
            channel: self
                .updates
                .backend
                .as_ref()
                .map_or(Channel::Disabled, |backend| backend.channel()),
            preferences: self.update_preferences(),
            pinned: self.updates.pinned,
            available: self
                .updates
                .offered
                .as_ref()
                .map(|r| r.sequence)
                .filter(|sequence| Some(*sequence) != self.updates.dismissed),
            busy: self.updates.job.is_some() || self.updates.installer_waiting.is_some(),
            status: self.updates.status,
        }));
    }
    pub(super) fn update_request(&mut self, request: Request) {
        if self.updates.installing() {
            return;
        }
        let Some(backend) = &self.updates.backend else {
            return;
        };
        let channel = backend.channel();
        match request {
            Request::Dismiss(sequence) => self.updates.dismissed = Some(sequence),
            Request::Save(preferences) if channel == Channel::Windows => {
                if let Err(error) = save(&mut self.settings, &self.paths.settings, preferences) {
                    eprintln!("update preferences: {error}");
                    self.updates.status = Status::SaveFailed;
                } else {
                    self.updates.deadline = None;
                    let cancel_startup = !preferences.startup
                        && self
                            .updates
                            .prepared
                            .as_ref()
                            .is_some_and(|install| install.automatic);
                    if self.updates.status == Status::SaveFailed
                        || (cancel_startup && self.updates.status == Status::WaitingForIdle)
                    {
                        self.updates.status = Status::Idle;
                    }
                    if !preferences.background.enabled {
                        self.updates.offered = None;
                    }
                    if cancel_startup {
                        self.updates.prepared = None;
                    }
                }
            }
            Request::CheckAndInstall
                if channel == Channel::Windows && self.updates.job.is_none() =>
            {
                self.updates.prepared = None;
                self.updates
                    .start(Job::Manual, |backend| match backend.check(false)? {
                        Some(offer) => Ok(Outcome::Prepared(backend.download(&offer)?)),
                        None => Ok(Outcome::Checked(None)),
                    });
            }
            Request::InstallOffered(sequence) if self.updates.job.is_none() => {
                let Some(offer) = self
                    .updates
                    .offered
                    .clone()
                    .filter(|offer| offer.sequence == sequence)
                else {
                    return;
                };
                self.updates.prepared = None;
                self.updates.start(Job::Download, move |backend| {
                    Ok(Outcome::Prepared(backend.download(&offer)?))
                });
            }
            Request::SelectLocal {
                key_filter,
                manifest_filter,
            } if matches!(channel, Channel::Portable | Channel::Windows)
                && self.updates.job.is_none() =>
            {
                self.updates.prepared = None;
                let picker = self.ui.clone();
                let pinned = self.updates.pinned;
                self.updates.start(Job::Local, move |backend| {
                    let (label, extension) = if pinned {
                        (manifest_filter, "json")
                    } else {
                        (key_filter, "pub")
                    };
                    let Some(path) = picker.pick_update(label, extension) else {
                        return Ok(Outcome::Cancelled);
                    };
                    if pinned {
                        Ok(Outcome::Prepared(path))
                    } else {
                        backend.pin(&path)?;
                        Ok(Outcome::Pinned)
                    }
                });
            }
            _ => return,
        }
        self.publish_updates();
    }
    fn history_ready_for_restart(&self) -> bool {
        self.retired_writes.is_empty()
            && !self.history_activity.pending()
            && self.history.write_state() == HistoryWriteState::Idle
            && !self.room.as_ref().is_some_and(|room| {
                room.message_changes.busy_for_update() || room.pending_send.is_some()
            })
    }

    fn start_installer(&mut self, path: PathBuf) {
        self.updates.start(Job::Install, move |backend| {
            backend.launch(&path).map(Outcome::Launched)
        });
    }
    pub(super) fn poll_updates(&mut self) {
        let Some(channel) = self
            .updates
            .backend
            .as_ref()
            .map(|backend| backend.channel())
        else {
            return;
        };
        if self.updates.installer_waiting.is_some() {
            self.updates.poll_installer();
            if self.updates.installer_waiting.is_none() {
                self.publish_updates();
            }
            return;
        }
        let preferences = self.update_preferences();
        let internet = channel == Channel::Windows
            && self.settings.network_mode == campfire_networking::mode::NetworkMode::Internet;
        if let Some((job, receiver)) = &self.updates.job {
            let job = *job;
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("update worker stopped".into()),
            };
            self.updates.job = None;
            if job != Job::Background {
                self.updates.status = Status::Idle;
            }
            match result {
                Ok(Outcome::Checked(offer)) if job == Job::Background => {
                    if internet && preferences.background.enabled {
                        self.updates.offered = offer.map(Arc::new);
                    }
                }
                Ok(Outcome::Checked(_)) => {
                    self.updates.status = Status::Current;
                    self.updates.offered = None;
                }
                Ok(Outcome::Prepared(path)) => {
                    let automatic = job == Job::Startup;
                    if !automatic || (internet && preferences.startup) {
                        self.updates.prepared = Some(PreparedInstall { path, automatic });
                        self.updates.status = Status::WaitingForIdle;
                    }
                }
                Ok(Outcome::Launched(waiting)) => {
                    self.updates.status = Status::InstallerStarted;
                    self.updates.installer_waiting = Some(waiting);
                    self.updates.poll_installer();
                }
                Ok(Outcome::Pinned) => {
                    self.updates.pinned = true;
                    self.updates.status = Status::KeySaved;
                }
                Ok(Outcome::Cancelled) => {}
                Err(_) if job == Job::Background => {}
                Err(_) => {
                    self.updates.status = match job {
                        Job::Download => Status::DownloadFailed,
                        Job::Local | Job::Install => Status::InstallFailed,
                        _ => Status::CheckFailed,
                    }
                }
            }
            if job == Job::Install && self.updates.status != Status::InstallerStarted {
                self.updates.upload_pause = None;
            }
            self.publish_updates();
        }
        if self.updates.job.is_some() || self.updates.status == Status::InstallerStarted {
            return;
        }
        if !std::mem::replace(&mut self.updates.startup_checked, true)
            && internet
            && preferences.startup
        {
            self.updates
                .start(Job::Startup, |backend| match backend.check(true)? {
                    Some(offer) => Ok(Outcome::Prepared(backend.download(&offer)?)),
                    None => Ok(Outcome::Checked(None)),
                });
            self.publish_updates();
            return;
        }
        if let Some(install) = &self.updates.prepared {
            // An explicit restart still waits for accepted messages and edits
            // from every room. Keep automatic installs out of ongoing calls.
            if !self.history_ready_for_restart() {
                return;
            }
            if install.automatic {
                if !internet
                    || !preferences.startup
                    || self.in_voice()
                    || self.calls.has_invitations()
                    || self.file_jobs.picking_attachments()
                    || self.room.as_ref().is_some_and(|room| {
                        room.sharing.busy_for_update() || room.transfers.busy_for_update()
                    })
                {
                    return;
                }
                if let Some(room) = &self.room {
                    let Some(pause) = room.connection.pause_uploads_if_idle() else {
                        return;
                    };
                    self.updates.upload_pause = Some(pause);
                }
            }
            if let Some(install) = self.updates.prepared.take() {
                self.start_installer(install.path);
                if self.updates.job.is_none() {
                    self.updates.upload_pause = None;
                }
                self.publish_updates();
                return;
            }
        }
        if self
            .updates
            .background_due(preferences.background, internet, Instant::now())
        {
            self.updates.start(Job::Background, |backend| {
                Ok(Outcome::Checked(backend.check(true)?))
            });
            self.publish_updates();
        } else if (!internet || !preferences.background.enabled)
            && self.updates.offered.take().is_some()
        {
            self.publish_updates();
        }
    }
}

#[cfg(windows)]
fn save(settings: &mut Settings, path: &std::path::Path, prefs: Preferences) -> anyhow::Result<()> {
    let previous = (
        settings.check_github_updates_at_startup,
        settings.github_update_checks,
    );
    settings.check_github_updates_at_startup = prefs.startup;
    settings.github_update_checks = prefs.background;
    if let Err(error) = crate::profile_settings::persist_preferences(path, settings) {
        (
            settings.check_github_updates_at_startup,
            settings.github_update_checks,
        ) = previous;
        return Err(error);
    }
    Ok(())
}
#[cfg(not(windows))]
fn save(_: &mut Settings, _: &std::path::Path, _: Preferences) -> anyhow::Result<()> {
    anyhow::bail!("official update settings require Windows")
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::updates::BackgroundChecks;

    #[test]
    fn background_checks_wait_for_saved_interval_and_reset_in_lan_mode() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut updates = Updates::new(None);
        let checks = BackgroundChecks {
            enabled: true,
            interval_minutes: 5,
        };
        assert!(!updates.background_due(BackgroundChecks::default(), true, at(0)));
        assert!(!updates.background_due(checks, true, at(0)));
        assert!(!updates.background_due(checks, true, at(299)));
        assert!(updates.background_due(checks, true, at(300)));
        assert!(!updates.background_due(checks, false, at(600)));
        assert!(!updates.background_due(checks, true, at(601)));
        assert!(updates.background_due(checks, true, at(901)));
        assert_eq!(
            BackgroundChecks {
                interval_minutes: 0,
                ..checks
            }
            .minutes(),
            30
        );
    }
}
