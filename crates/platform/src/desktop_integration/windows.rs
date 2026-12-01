use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{
            ASFW_ANY, AllowSetForegroundWindow, HWND_BROADCAST, PostMessageW,
            RegisterWindowMessageW,
        },
    },
    core::{PCWSTR, w},
};

const INSTANCE_NAME: PCWSTR = w!("Local\\Campfire.Desktop.Instance.v1");
mod activation;
pub use activation::NativeActivation;
const STARTUP_LINK: &str = "Campfire.lnk";
#[cfg(not(any(test, feature = "ui-fixture", feature = "test-support")))]
const STARTUP_APPROVAL: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";

/// A kernel object, scoped to the Windows session, independent of EXE/data paths.
pub struct InstanceGuard(HANDLE);
impl InstanceGuard {
    pub fn acquire() -> anyhow::Result<Option<Self>> {
        Self::acquire_named(INSTANCE_NAME, true)
    }
    pub fn acquire_for_update() -> anyhow::Result<Option<Self>> {
        Self::acquire_named(INSTANCE_NAME, false)
    }
    fn acquire_named(name: PCWSTR, notify: bool) -> anyhow::Result<Option<Self>> {
        // GetLastError must be read immediately after CreateMutexW.
        let handle = unsafe { CreateMutexW(None, false, name)? };
        let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let guard = Self(handle);
        if already_running {
            if notify {
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    let _ = PostMessageW(
                        Some(HWND_BROADCAST),
                        activation_message(),
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            drop(guard);
            return Ok(None);
        }
        Ok(Some(guard))
    }
}
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn activation_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("Campfire.Desktop.Activate.v1")) }
}

fn window_activation_message() -> u32 {
    #[cfg(any(test, feature = "ui-fixture", feature = "test-support"))]
    {
        // Test windows must not react to the production activation broadcast.
        let name = wide(std::ffi::OsStr::new(&format!(
            "Campfire.Test.Activate.{}",
            std::process::id()
        )));
        unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
    }
    #[cfg(not(any(test, feature = "ui-fixture", feature = "test-support")))]
    {
        activation_message()
    }
}

#[cfg(any(test, feature = "ui-fixture", feature = "test-support"))]
fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    value.encode_wide().chain(Some(0)).collect()
}
#[cfg(any(test, feature = "ui-fixture", feature = "test-support"))]
fn startup_link() -> anyhow::Result<PathBuf> {
    Ok(campfire_infrastructure::storage::initialize_fixture()?
        .settings
        .join("TestStartup")
        .join(STARTUP_LINK))
}
#[cfg(not(any(test, feature = "ui-fixture", feature = "test-support")))]
fn startup_link() -> anyhow::Result<PathBuf> {
    let roaming = std::env::var_os("APPDATA")
        .ok_or_else(|| anyhow::anyhow!("Не найдена системная папка автозагрузки"))?;
    Ok(PathBuf::from(roaming)
        .join(r"Microsoft\Windows\Start Menu\Programs\Startup")
        .join(STARTUP_LINK))
}
#[cfg(any(test, feature = "ui-fixture", feature = "test-support"))]
pub fn startup_enabled() -> bool {
    startup_link().is_ok_and(|path| path.is_file())
}
#[cfg(not(any(test, feature = "ui-fixture", feature = "test-support")))]
pub fn startup_enabled() -> bool {
    if !startup_link().is_ok_and(|path| path.is_file()) {
        return false;
    }
    match windows_registry::CURRENT_USER
        .open(STARTUP_APPROVAL)
        .and_then(|key| key.get_value(STARTUP_LINK))
    {
        Ok(value) => !matches!(value.first(), Some(3 | 7)),
        Err(_) => true,
    }
}
pub fn set_startup(enabled: bool) -> anyhow::Result<()> {
    let link = startup_link()?;
    if enabled {
        let executable = std::env::current_exe()?;
        std::fs::create_dir_all(
            link.parent()
                .ok_or_else(|| anyhow::anyhow!("Нет папки автозагрузки"))?,
        )?;
        let mut shortcut = mslnk::ShellLink::new(&executable)?;
        shortcut.set_name(Some("Campfire".into()));
        shortcut.set_icon_location(Some(executable.to_string_lossy().into_owned()));
        #[cfg(feature = "ui-fixture")]
        shortcut.set_arguments(Some("--ui-fixture".into()));
        shortcut.create_lnk(&link)?;
        #[cfg(not(any(test, feature = "ui-fixture", feature = "test-support")))]
        windows_registry::CURRENT_USER
            .create(STARTUP_APPROVAL)?
            .set_bytes(
                STARTUP_LINK,
                windows_registry::Type::Bytes,
                &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            )?;
    } else {
        match std::fs::remove_file(link) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_lock_rejects_a_second_copy_until_first_exits() {
        let name = wide(std::ffi::OsStr::new(&format!(
            "Local\\Campfire.Test.{}",
            campfire_infrastructure::random_id()
        )));
        let first = InstanceGuard::acquire_named(PCWSTR(name.as_ptr()), false)
            .unwrap()
            .unwrap();
        assert!(
            InstanceGuard::acquire_named(PCWSTR(name.as_ptr()), false)
                .unwrap()
                .is_none()
        );
        drop(first);
        assert!(
            InstanceGuard::acquire_named(PCWSTR(name.as_ptr()), false)
                .unwrap()
                .is_some()
        );
    }
}
