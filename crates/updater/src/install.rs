use super::package::{EXECUTABLE_NAME, UpdateRelease, read_small_file, verified_manifest};
use anyhow::{Context, ensure};
use iroh_base::PublicKey;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
    process::Command,
};
#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    },
    core::HRESULT,
};

const UPDATE_DIRECTORY: &str = "Updates";
#[cfg(windows)]
const INSTALLER_NAME: &str = "CampfireUpdater.exe";
#[cfg(target_os = "linux")]
const INSTALLER_NAME: &str = "CampfireUpdater";
const TRUST_STATE_NAME: &str = "publisher.json";
#[cfg(windows)]
pub(super) const PREVIOUS_EXECUTABLE: &str = "Campfire.previous.exe";
#[cfg(target_os = "linux")]
pub(super) const PREVIOUS_EXECUTABLE: &str = "Campfire.previous";
const EXIT_TIMEOUT_MS: u32 = 20_000;

#[derive(Clone, Copy, Debug)]
pub enum InstallerFailure {
    SettingsRequired,
    RequiresClosedApp,
    Relaunch,
}

impl std::fmt::Display for InstallerFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::SettingsRequired => "the installer must be launched from Campfire settings",
            Self::RequiresClosedApp => "Campfire is still running",
            Self::Relaunch => "the update was applied but Campfire could not restart",
        })
    }
}

impl std::error::Error for InstallerFailure {}

fn installation_paths(installer: &Path) -> anyhow::Result<(&Path, &Path)> {
    let updates = installer.parent().context("No update directory")?;
    let data = updates.parent().context("No data directory")?;
    ensure!(
        installer.file_name() == Some(OsStr::new(INSTALLER_NAME))
            && updates.file_name() == Some(OsStr::new(UPDATE_DIRECTORY))
            && data.file_name() == Some(OsStr::new("DataCampfire")),
        InstallerFailure::SettingsRequired
    );
    Ok((updates, data))
}

/// Locates the portable profile for an error dialog in a validated installer layout.
pub fn installer_settings_directory() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let (_, data) = installation_paths(&executable).ok()?;
    Some(data.join("Settings"))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UpdateTrust {
    publisher: PublicKey,
    accepted_release: Option<UpdateRelease>,
}

impl UpdateTrust {
    fn read(directory: &Path) -> anyhow::Result<Self> {
        let bytes = match read_small_file(&directory.join(TRUST_STATE_NAME), 4096) {
            #[cfg(windows)]
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Self {
                    publisher: super::github::publisher()?,
                    accepted_release: None,
                });
            }
            result => result.context("Не удалось прочитать доверенный ключ обновлений")?,
        };
        serde_json::from_slice(&bytes).context("Повреждены данные доверия к обновлениям")
    }

    fn write(&self, directory: &Path) -> anyhow::Result<()> {
        campfire_infrastructure::storage::write_atomically(
            &directory.join(TRUST_STATE_NAME),
            &serde_json::to_vec(self)?,
        )
    }

    fn verify(&self, manifest: &Path) -> anyhow::Result<UpdateRelease> {
        let release = verified_manifest(manifest, self.publisher)?;
        self.check_sequence(&release)?;
        Ok(release)
    }

    fn check_sequence(&self, release: &UpdateRelease) -> anyhow::Result<()> {
        #[cfg(windows)]
        if self.publisher == super::github::publisher()? {
            ensure!(
                release.sequence >= super::github::BUILTIN_SEQUENCE,
                "Этот выпуск старее установленной версии"
            );
        }
        if let Some(accepted) = &self.accepted_release {
            ensure!(
                release.sequence > accepted.sequence || release == accepted,
                "Нельзя установить выпуск старее сохранённого или заменить выпуск с тем же номером"
            );
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn github_manifest(data: &Path, bytes: &[u8]) -> anyhow::Result<UpdateRelease> {
    let trust = UpdateTrust::read(&data.join(UPDATE_DIRECTORY))?;
    ensure!(
        trust.publisher == super::github::publisher()?,
        "В профиле выбран другой издатель. Используйте его локальный пакет обновления"
    );
    let release = super::package::verified_manifest_bytes(bytes, trust.publisher)?;
    trust.check_sequence(&release)?;
    Ok(release)
}

pub(super) fn publisher_is_pinned(data: &Path) -> bool {
    data.join(UPDATE_DIRECTORY).join(TRUST_STATE_NAME).exists()
}

pub(super) fn pin_publisher(data: &Path, key_file: &Path) -> anyhow::Result<()> {
    let public_key =
        read_small_file(key_file, 128).context("Не удалось прочитать ключ издателя")?;
    let publisher = std::str::from_utf8(&public_key)?
        .trim()
        .parse()
        .context("Некорректный открытый ключ издателя")?;
    let directory = data.join(UPDATE_DIRECTORY);
    fs::create_dir_all(&directory)?;
    ensure!(!publisher_is_pinned(data), "Ключ издателя уже сохранён");
    UpdateTrust {
        publisher,
        accepted_release: None,
    }
    .write(&directory)
}

pub(super) fn checked_release(data: &Path, manifest: &Path) -> anyhow::Result<UpdateRelease> {
    let release = UpdateTrust::read(&data.join(UPDATE_DIRECTORY))?.verify(manifest)?;
    release.verify_executable(&manifest.with_file_name(EXECUTABLE_NAME), &mut io::sink())?;
    Ok(release)
}

pub(super) fn launch_installer(
    data: &Path,
    manifest: &Path,
    release: &UpdateRelease,
) -> anyhow::Result<campfire_application::updates::InstallerWaiting> {
    ensure!(!cfg!(test), "Установка недоступна в тестовом окне");
    let running = std::env::current_exe()?;
    let installed_name = running
        .file_name()
        .context("Не удалось определить имя Campfire")?;
    let manifest = manifest.canonicalize()?;
    let installer = data.join(UPDATE_DIRECTORY).join(INSTALLER_NAME);
    fs::copy(&running, &installer).context("Не удалось подготовить программу обновления")?;
    let mut child = Command::new(installer)
        .arg("--apply-portable-update")
        .arg(installed_name)
        .arg(manifest)
        .arg(release.approval()?)
        .arg(std::process::id().to_string())
        .current_dir(running.parent().context("Не найдена папка Campfire")?)
        .spawn()
        .context("Не удалось запустить программу обновления")?;
    // The helper may be kept alive by an error dialog after wait_for_exit expired.
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_millis(EXIT_TIMEOUT_MS.into());
    Ok(Box::new(move || {
        Ok(child.try_wait()?.is_none() && std::time::Instant::now() < deadline)
    }))
}

/// Removes a leftover staged installer when the regular app starts.
pub fn remove_installer(data: &Path) {
    let _ = fs::remove_file(data.join(UPDATE_DIRECTORY).join(INSTALLER_NAME));
}

/// Validates the installer location and waits for the old process to exit.
/// Holds the caller's instance guard through replacement and releases it before relaunch.
pub(super) fn run_installer<Guard>(
    installed_name: &OsStr,
    manifest: &Path,
    approval: &str,
    running_pid: u32,
    lock_installation: impl FnOnce(&Path) -> anyhow::Result<Guard>,
) -> anyhow::Result<()> {
    let installer = std::env::current_exe()?;
    let (updates, data) = installation_paths(&installer)?;
    let install_directory = data.parent().context("Не найдена папка Campfire")?;
    let executable_name = Path::new(installed_name);
    let mut components = executable_name.components();
    ensure!(
        matches!(components.next(), Some(Component::Normal(_)))
            && components.next().is_none()
            && executable_name.file_name() == Some(installed_name)
            && manifest.is_absolute(),
        "Некорректный путь обновления"
    );
    wait_for_exit(running_pid)?;
    let installation_guard = lock_installation(install_directory)?;
    let executable = install_directory.join(executable_name);
    apply(updates, &executable, manifest, approval)?;
    drop(installation_guard);
    Command::new(executable)
        .current_dir(install_directory)
        .spawn()
        .context(InstallerFailure::Relaunch)?;
    Ok(())
}

#[cfg(windows)]
fn wait_for_exit(running_pid: u32) -> anyhow::Result<()> {
    let process = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, running_pid) } {
        Ok(process) => process,
        Err(error) if error.code() == HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) => {
            return Ok(());
        }
        Err(error) => return Err(error).context("Не удалось дождаться закрытия Campfire"),
    };
    let status = unsafe { WaitForSingleObject(process, EXIT_TIMEOUT_MS) };
    unsafe { CloseHandle(process) }?;
    ensure!(status == WAIT_OBJECT_0, InstallerFailure::RequiresClosedApp);
    Ok(())
}

#[cfg(target_os = "linux")]
fn wait_for_exit(running_pid: u32) -> anyhow::Result<()> {
    use rustix::{
        event::{PollFd, PollFlags, Timespec, poll},
        io::Errno,
        process::{Pid, PidfdFlags, pidfd_open},
    };

    let pid =
        Pid::from_raw(i32::try_from(running_pid)?).context("Некорректный процесс Campfire")?;
    let process = match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(process) => process,
        Err(Errno::SRCH) => return Ok(()),
        Err(error) => return Err(error).context("Не удалось дождаться закрытия Campfire"),
    };
    let mut poll_descriptors = [PollFd::new(&process, PollFlags::IN)];
    let timeout = Timespec {
        tv_sec: i64::from(EXIT_TIMEOUT_MS / 1000),
        tv_nsec: 0,
    };
    ensure!(
        poll(&mut poll_descriptors, Some(&timeout))? > 0
            && poll_descriptors[0].revents().contains(PollFlags::IN),
        InstallerFailure::RequiresClosedApp
    );
    Ok(())
}

pub(super) fn apply(
    directory: &Path,
    installed: &Path,
    manifest: &Path,
    approval: &str,
) -> anyhow::Result<()> {
    let mut trust = UpdateTrust::read(directory)?;
    let release = trust.verify(manifest)?;
    ensure!(
        release.approval()? == approval,
        "Выбранный выпуск изменился"
    );
    if release.matches_installed(installed)? {
        release.verify_executable(&manifest.with_file_name(EXECUTABLE_NAME), &mut io::sink())?;
        trust.accepted_release = Some(release);
        return trust.write(directory);
    }

    let staging_path = directory.join("verified-update.tmp");
    let backup_path = directory.join("previous-executable.tmp");
    let result = (|| {
        let mut staged = open_staging_file(&staging_path)?;
        release.verify_executable(&manifest.with_file_name(EXECUTABLE_NAME), &mut staged)?;
        staged.sync_all()?;
        drop(staged);

        let mut previous = open_staging_file(&backup_path)?;
        io::copy(&mut File::open(installed)?, &mut previous)?;
        previous.sync_all()?;
        drop(previous);
        fs::rename(&backup_path, directory.join(PREVIOUS_EXECUTABLE))
            .context("Не удалось сохранить прежний Campfire.exe")?;

        // Record the release before replacement. A failed or interrupted swap
        // can be retried only with the same signed bytes or a newer release.
        trust.accepted_release = Some(release);
        trust.write(directory)?;
        fs::rename(&staging_path, installed).context("Не удалось заменить Campfire.exe")
    })();
    for path in [staging_path, backup_path] {
        let _ = fs::remove_file(path);
    }
    result
}

fn open_staging_file(path: &Path) -> io::Result<File> {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o700);
    }
    options.open(path)
}
