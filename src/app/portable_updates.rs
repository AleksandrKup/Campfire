use super::Campfire;
use crate::localization::tr;
#[cfg(windows)]
use crate::ui::status_banner;
use crate::{portable_update, ui::settings as settings_ui};
use eframe::egui;
#[cfg(windows)]
use std::time::{Duration, Instant};
use std::{path::Path, sync::mpsc};

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub(super) struct BackgroundChecks {
    enabled: bool,
    interval_minutes: u16,
}

#[cfg(windows)]
const CHECK_INTERVALS: [u16; 5] = [5, 15, 30, 60, 120];

#[cfg(windows)]
impl Default for BackgroundChecks {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_minutes: 30,
        }
    }
}

#[cfg(windows)]
impl BackgroundChecks {
    fn interval_minutes(self) -> u16 {
        if CHECK_INTERVALS.contains(&self.interval_minutes) {
            self.interval_minutes
        } else {
            Self::default().interval_minutes
        }
    }
}

#[derive(Default)]
pub(super) struct PortableUpdateJob {
    pending: Option<mpsc::Receiver<anyhow::Result<UpdateOutcome>>>,
    error: Option<String>,
    #[cfg(windows)]
    startup_checked: bool,
    #[cfg(windows)]
    github_result: GithubStatus,
    #[cfg(windows)]
    automatic_package: Option<std::path::PathBuf>,
    #[cfg(windows)]
    background_check_at: Option<Instant>,
    #[cfg(windows)]
    available: Option<portable_update::GithubRelease>,
    #[cfg(windows)]
    dismissed_sequence: Option<u64>,
    #[cfg(windows)]
    installing_from_notice: bool,
}

#[cfg(windows)]
#[derive(Default)]
enum GithubStatus {
    #[default]
    Unchecked,
    Current,
}

#[derive(Debug, PartialEq, Eq)]
enum UpdateOutcome {
    #[cfg(windows)]
    GithubPrepared {
        manifest: std::path::PathBuf,
        automatic: bool,
    },
    #[cfg(windows)]
    GithubCurrent,
    #[cfg(windows)]
    BackgroundChecked(Option<portable_update::GithubRelease>),
    #[cfg(windows)]
    BackgroundCheckFailed,
    Cancelled,
    PublisherSaved,
    InstallerStarted,
}

impl PortableUpdateJob {
    #[cfg(windows)]
    fn take_startup_check(
        &mut self,
        enabled: bool,
        mode: crate::networking::mode::NetworkMode,
    ) -> bool {
        let first_poll = !std::mem::replace(&mut self.startup_checked, true);
        first_poll
            && enabled
            && mode == crate::networking::mode::NetworkMode::Internet
            && self.pending.is_none()
    }

    #[cfg(windows)]
    fn take_background_check(
        &mut self,
        settings: BackgroundChecks,
        internet: bool,
        now: Instant,
    ) -> bool {
        if !settings.enabled || !internet {
            self.background_check_at = None;
            self.available = None;
            return false;
        }
        let next_check = now + Duration::from_secs(u64::from(settings.interval_minutes()) * 60);
        let deadline = self.background_check_at.get_or_insert(next_check);
        if now < *deadline || self.pending.is_some() {
            return false;
        }
        *deadline = next_check;
        true
    }

    fn start(
        &mut self,
        context: egui::Context,
        work: impl FnOnce() -> anyhow::Result<UpdateOutcome> + Send + 'static,
    ) -> std::io::Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("portable-update".into())
            .spawn(move || {
                let _ = sender.send(work());
                context.request_repaint();
            })?;
        self.pending = Some(receiver);
        Ok(())
    }

    fn poll(&mut self) -> Option<anyhow::Result<UpdateOutcome>> {
        let result = match self.pending.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!(tr!(could_not_finish_checking_for_updates)))
            }
        };
        self.pending = None;
        Some(result)
    }
}

impl Campfire {
    #[cfg(windows)]
    fn prepare_github_update(&mut self, automatic: bool) {
        let data = self.paths.root.clone();
        self.portable_update_job.error = None;
        self.portable_update_job.installing_from_notice = false;
        self.portable_update_job.automatic_package = None;
        self.portable_update_job.github_result = GithubStatus::Unchecked;
        if let Err(error) = self
            .portable_update_job
            .start(self.context.clone(), move || {
                let Some(release) = portable_update::check_latest(&data, automatic)? else {
                    return Ok(UpdateOutcome::GithubCurrent);
                };
                let manifest = portable_update::download(&data, &release)?;
                Ok(UpdateOutcome::GithubPrepared {
                    manifest,
                    automatic,
                })
            })
        {
            self.portable_update_job.error = Some(error.to_string());
        }
    }

    #[cfg(windows)]
    pub(super) fn draw_update_notice(&mut self, interface: &mut egui::Ui) {
        let job = &self.portable_update_job;
        let Some(release) = &job.available else {
            return;
        };
        let sequence = release.release.sequence;
        if job.dismissed_sequence == Some(sequence) {
            return;
        }
        let busy = job.pending.is_some();
        let notice_install = job.installing_from_notice;
        let (closed, update_clicked) = status_banner::frame()
            .show(interface, |interface| {
                interface.set_width(interface.available_width());
                let actions = status_banner::right_aligned_row(interface, |interface| {
                    let closed = interface.small_button(tr!(close)).clicked();
                    let update_clicked = interface
                        .add_enabled(!busy, egui::Link::new(tr!(update_and_restart)))
                        .clicked();
                    interface.add(
                        egui::Label::new(tr!(github_update_available, sequence = sequence)).wrap(),
                    );
                    (closed, update_clicked)
                });
                if notice_install && busy {
                    status_banner::right_aligned_row(interface, |interface| {
                        interface.label(tr!(preparing_update));
                        interface.spinner();
                    });
                }
                if notice_install && let Some(error) = &job.error {
                    status_banner::right_aligned_row(interface, |interface| {
                        interface.add(
                            egui::Label::new(
                                egui::RichText::new(error).color(crate::ui::theme::danger_color()),
                            )
                            .wrap(),
                        );
                    });
                }
                actions
            })
            .inner;
        if closed {
            self.portable_update_job.dismissed_sequence = Some(sequence);
        } else if update_clicked {
            self.install_offered_update();
        }
    }

    #[cfg(windows)]
    fn install_offered_update(&mut self) {
        let job = &mut self.portable_update_job;
        let Some(release) = job.available.clone() else {
            return;
        };
        let data = self.paths.root.clone();
        job.error = None;
        job.installing_from_notice = true;
        job.automatic_package = None;
        if let Err(error) = job.start(self.context.clone(), move || {
            let manifest = portable_update::download(&data, &release)?;
            Ok(UpdateOutcome::GithubPrepared {
                manifest,
                automatic: false,
            })
        }) {
            job.error = Some(error.to_string());
        }
    }

    #[cfg(windows)]
    fn draw_github_updates(&mut self, interface: &mut egui::Ui) {
        let busy = self.portable_update_job.pending.is_some();
        if interface
            .checkbox(
                &mut self.settings.check_github_updates_at_startup,
                tr!(update_automatically_at_startup_in_internet_mode),
            )
            .changed()
        {
            self.save_settings();
        }
        let previous = self.settings.github_update_checks;
        let settings = &mut self.settings.github_update_checks;
        interface.checkbox(&mut settings.enabled, tr!(github_check_while_running));
        interface.add_enabled_ui(settings.enabled, |interface| {
            interface.horizontal_wrapped(|interface| {
                interface.label(tr!(github_check_interval));
                egui::ComboBox::from_id_salt("github_check_interval")
                    .selected_text(tr!(
                        github_check_minutes,
                        minutes = settings.interval_minutes()
                    ))
                    .show_ui(interface, |interface| {
                        for minutes in CHECK_INTERVALS {
                            interface.selectable_value(
                                &mut settings.interval_minutes,
                                minutes,
                                tr!(github_check_minutes, minutes = minutes),
                            );
                        }
                    });
            });
        });
        if previous != *settings {
            self.portable_update_job.background_check_at = None;
            self.save_settings();
        }
        if interface
            .add_enabled(!busy, egui::Button::new(tr!(update_and_restart)))
            .clicked()
        {
            self.prepare_github_update(false);
        }
        match &self.portable_update_job.github_result {
            GithubStatus::Current => {
                interface.label(tr!(the_latest_release_is_installed));
            }
            GithubStatus::Unchecked => {}
        }
        if self.portable_update_job.automatic_package.is_some() {
            interface.label(tr!(
                update_downloaded_campfire_will_restart_once_calls_streams_and
            ));
        }
        interface.separator();
    }

    pub(super) fn draw_portable_updates(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, tr!(updates), |interface| {
            #[cfg(windows)]
            self.draw_github_updates(interface);
            #[cfg(target_os = "linux")]
            if crate::desktop_integration::package_launcher().is_some() {
                interface.label(tr!(campfire_was_installed_from_a_deb_package_install_the));
                return;
            }
            let pinned = portable_update::publisher_is_pinned(&self.paths.root);
            let busy = self.portable_update_job.pending.is_some();
            let button = if pinned {
                interface.label(tr!(choose_the_signed_manifest_in_the_folder_containing_the));
                tr!(choose_package_and_restart)
            } else {
                interface.label(tr!(add_the_publisher_s_public_key_to_install_a));
                tr!(add_publisher_key)
            };
            if busy {
                interface.horizontal(|interface| {
                    interface.spinner();
                    interface.label(tr!(preparing_update));
                });
            }
            if interface
                .add_enabled(!busy, egui::Button::new(button))
                .clicked()
            {
                let data = self.paths.root.clone();
                self.portable_update_job.error = None;
                #[cfg(windows)]
                {
                    self.portable_update_job.installing_from_notice = false;
                }
                let result = self
                    .portable_update_job
                    .start(interface.ctx().clone(), move || {
                        if pinned {
                            choose_portable_update(&data)
                        } else {
                            choose_publisher_key(&data)
                        }
                    });
                if let Err(error) = result {
                    self.portable_update_job.error =
                        Some(tr!(could_not_start_checking_for_updates, error = error));
                }
            }
            if let Some(error) = &self.portable_update_job.error {
                interface.colored_label(crate::ui::theme::danger_color(), error);
            }
        });
    }

    pub(super) fn poll_portable_update(&mut self) {
        #[cfg(all(windows, not(test)))]
        if self.portable_update_job.take_startup_check(
            self.settings.check_github_updates_at_startup,
            self.active_network_mode,
        ) {
            self.prepare_github_update(true);
        }
        #[cfg(windows)]
        let internet = self.active_network_mode == crate::networking::mode::NetworkMode::Internet;
        #[cfg(windows)]
        if self.portable_update_job.take_background_check(
            self.settings.github_update_checks,
            internet,
            Instant::now(),
        ) && !cfg!(test)
        {
            let data = self.paths.root.clone();
            let _ = self
                .portable_update_job
                .start(self.context.clone(), move || {
                    Ok(match portable_update::check_latest(&data, true) {
                        Ok(release) => UpdateOutcome::BackgroundChecked(release),
                        Err(_) => UpdateOutcome::BackgroundCheckFailed,
                    })
                });
        }
        match self.portable_update_job.poll() {
            #[cfg(windows)]
            Some(Ok(UpdateOutcome::BackgroundChecked(release))) => {
                if internet && self.settings.github_update_checks.enabled {
                    self.portable_update_job.available = release;
                }
            }
            #[cfg(windows)]
            Some(Ok(UpdateOutcome::BackgroundCheckFailed)) => {}
            #[cfg(windows)]
            Some(Ok(UpdateOutcome::GithubCurrent)) => {
                self.portable_update_job.github_result = GithubStatus::Current;
                self.portable_update_job.available = None;
            }
            #[cfg(windows)]
            Some(Ok(UpdateOutcome::GithubPrepared {
                manifest,
                automatic,
            })) => {
                if automatic {
                    self.portable_update_job.automatic_package = Some(manifest);
                } else {
                    self.install_github_update(&manifest);
                }
            }
            Some(Ok(UpdateOutcome::PublisherSaved)) => {
                self.status = tr!(publisher_key_saved).into();
            }
            Some(Ok(UpdateOutcome::InstallerStarted)) => {
                self.exiting = true;
                self.context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(Err(error)) => self.portable_update_job.error = Some(format!("{error:#}")),
            Some(Ok(UpdateOutcome::Cancelled)) | None => {}
        }
        #[cfg(windows)]
        if self.settings.check_github_updates_at_startup
            && self.active_network_mode == crate::networking::mode::NetworkMode::Internet
            && self.portable_update_job.pending.is_none()
            && !self.exiting
            && !self.call.busy_for_incoming(false)
            && self.call.pending_voice_channel.is_none()
            && self.sharing.is_none()
            && self.pending_share.is_none()
            && self.players.is_empty()
            && !self
                .chat
                .downloads
                .values()
                .any(|progress| progress.snapshot().phase.active())
            && let Some(manifest) = self.portable_update_job.automatic_package.take()
        {
            self.install_github_update(&manifest);
        }
    }

    #[cfg(windows)]
    fn install_github_update(&mut self, manifest: &Path) {
        match install_update(&self.paths.root, manifest) {
            Ok(_) => {
                self.exiting = true;
                self.context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(error) => self.portable_update_job.error = Some(format!("{error:#}")),
        }
    }
}

fn choose_publisher_key(data: &Path) -> anyhow::Result<UpdateOutcome> {
    let Some(key_file) = rfd::FileDialog::new()
        .add_filter(tr!(publisher_public_key), &["pub"])
        .pick_file()
    else {
        return Ok(UpdateOutcome::Cancelled);
    };
    portable_update::pin_publisher(data, &key_file)?;
    Ok(UpdateOutcome::PublisherSaved)
}

fn choose_portable_update(data: &Path) -> anyhow::Result<UpdateOutcome> {
    let Some(manifest) = rfd::FileDialog::new()
        .add_filter(tr!(campfire_update_manifest), &["json"])
        .pick_file()
    else {
        return Ok(UpdateOutcome::Cancelled);
    };
    install_update(data, &manifest)
}

fn install_update(data: &Path, manifest: &Path) -> anyhow::Result<UpdateOutcome> {
    let release = portable_update::checked_release(data, manifest)?;
    portable_update::launch_installer(data, manifest, &release)?;
    Ok(UpdateOutcome::InstallerStarted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[cfg(windows)]
    #[test]
    fn startup_checks_once_in_internet_mode_and_preserves_an_explicit_opt_out() -> anyhow::Result<()>
    {
        use crate::{app::Settings, networking::mode::NetworkMode};
        let mut settings: Settings = serde_json::from_str("{}")?;
        let mut job = PortableUpdateJob::default();
        assert!(job.take_startup_check(
            settings.check_github_updates_at_startup,
            settings.network_mode
        ));
        assert!(!job.take_startup_check(true, NetworkMode::Internet));
        settings.check_github_updates_at_startup = false;
        let restored: Settings = serde_json::from_slice(&serde_json::to_vec(&settings)?)?;
        assert!(!PortableUpdateJob::default().take_startup_check(
            restored.check_github_updates_at_startup,
            NetworkMode::Internet
        ));
        let mut lan = PortableUpdateJob::default();
        assert!(!lan.take_startup_check(true, NetworkMode::LocalNetwork));
        assert!(!lan.take_startup_check(true, NetworkMode::Internet));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn background_checks_wait_for_the_saved_interval_and_skip_lan() -> anyhow::Result<()> {
        let mut job = PortableUpdateJob::default();
        let now = Instant::now();
        let disabled = BackgroundChecks::default();
        assert!(!job.take_background_check(disabled, true, now));
        let enabled: BackgroundChecks =
            serde_json::from_str(r#"{"enabled":true,"interval_minutes":5}"#)?;
        let round_trip: BackgroundChecks = serde_json::from_slice(&serde_json::to_vec(&enabled)?)?;
        assert_eq!(round_trip.interval_minutes(), 5);
        assert!(!job.take_background_check(round_trip, true, now));
        assert!(!job.take_background_check(round_trip, true, now + Duration::from_secs(299)));
        assert!(job.take_background_check(round_trip, true, now + Duration::from_secs(300)));
        assert!(!job.take_background_check(round_trip, false, now + Duration::from_secs(600)));
        assert!(!job.take_background_check(round_trip, true, now + Duration::from_secs(601)));
        assert!(job.take_background_check(round_trip, true, now + Duration::from_secs(901)));
        let invalid: BackgroundChecks = serde_json::from_str(r#"{"interval_minutes":0}"#)?;
        assert_eq!(invalid.interval_minutes(), 30);
        Ok(())
    }

    #[test]
    fn waiting_for_an_update_leaves_polling_free_and_blocks_duplicate_jobs() -> anyhow::Result<()> {
        let mut job = PortableUpdateJob::default();
        let (release, waiting) = mpsc::channel();
        let context = egui::Context::default();
        job.start(context.clone(), move || {
            waiting.recv_timeout(Duration::from_secs(5))?;
            Ok(UpdateOutcome::InstallerStarted)
        })?;
        job.start(context, || {
            panic!("duplicate portable update job");
        })?;
        for _ in 0..100 {
            assert!(job.poll().is_none());
        }
        release.send(())?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = job.poll() {
                assert_eq!(result?, UpdateOutcome::InstallerStarted);
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(job.pending.is_none());
        Ok(())
    }
}
