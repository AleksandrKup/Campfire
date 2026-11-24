use super::Campfire;
use crate::{portable_update, ui::settings as settings_ui};
use eframe::egui;
use std::{path::Path, sync::mpsc};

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

    fn start(
        &mut self,
        context: egui::Context,
        work: impl FnOnce() -> anyhow::Result<UpdateOutcome> + Send + 'static,
    ) -> std::io::Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        self.error = None;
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
                Err(anyhow::anyhow!("Не удалось завершить проверку обновления"))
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
    fn draw_github_updates(&mut self, interface: &mut egui::Ui) {
        let busy = self.portable_update_job.pending.is_some();
        if interface
            .checkbox(
                &mut self.settings.check_github_updates_at_startup,
                "Автоматически обновлять при запуске в режиме «Интернет»",
            )
            .changed()
        {
            self.save_settings();
        }
        if interface
            .add_enabled(!busy, egui::Button::new("Обновить и перезапустить"))
            .clicked()
        {
            self.prepare_github_update(false);
        }
        match &self.portable_update_job.github_result {
            GithubStatus::Current => {
                interface.label("Установлен последний выпуск");
            }
            GithubStatus::Unchecked => {}
        }
        if self.portable_update_job.automatic_package.is_some() {
            interface.label("Обновление скачано. Campfire перезапустится после звонка, трансляции или загрузки файлов.");
        }
        interface.separator();
    }

    pub(super) fn draw_portable_updates(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, "Обновления", |interface| {
            #[cfg(windows)]
            self.draw_github_updates(interface);
            #[cfg(target_os = "linux")]
            if crate::desktop_integration::package_launcher().is_some() {
                interface.label("Campfire установлен из пакета .deb. Установи новую версию через менеджер пакетов, затем перезапусти Campfire.");
                return;
            }
            let pinned = portable_update::publisher_is_pinned(&self.paths.root);
            let busy = self.portable_update_job.pending.is_some();
            let button = if pinned {
                interface.label(
                    "Выберите подписанный манифест из папки рядом с новой сборкой Campfire.",
                );
                "Выбрать пакет и перезапустить"
            } else {
                interface
                    .label("Для установки локального пакета добавьте открытый ключ его издателя.");
                "Добавить ключ издателя"
            };
            if busy {
                interface.horizontal(|interface| {
                    interface.spinner();
                    interface.label("Подготовка обновления…");
                });
            }
            if interface
                .add_enabled(!busy, egui::Button::new(button))
                .clicked()
            {
                let data = self.paths.root.clone();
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
                        Some(format!("Не удалось начать проверку обновления: {error}"));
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
        match self.portable_update_job.poll() {
            #[cfg(windows)]
            Some(Ok(UpdateOutcome::GithubCurrent)) => {
                self.portable_update_job.github_result = GithubStatus::Current;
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
                self.status = "Ключ издателя сохранён".into();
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
        .add_filter("Открытый ключ издателя", &["pub"])
        .pick_file()
    else {
        return Ok(UpdateOutcome::Cancelled);
    };
    portable_update::pin_publisher(data, &key_file)?;
    Ok(UpdateOutcome::PublisherSaved)
}

fn choose_portable_update(data: &Path) -> anyhow::Result<UpdateOutcome> {
    let Some(manifest) = rfd::FileDialog::new()
        .add_filter("Манифест обновления Campfire", &["json"])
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
