use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::Cell, path::PathBuf, sync::mpsc};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
        },
        System::Threading::CreateMutexW,
        UI::{
            Shell::{
                DefSubclassProc, ExtractIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_REALTIME,
                NIF_TIP, NIIF_LARGE_ICON, NIIF_NOSOUND, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NIN_BALLOONUSERCLICK, NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const SUBCLASS_ID: usize = 0x43414D50;
const INSTANCE_NAME: PCWSTR = w!("Local\\Campfire.Desktop.Instance.v1");
#[cfg(test)]
mod notification_tests;
mod tray_menu;
const TRAY_MESSAGE: u32 = WM_APP + 71;
const STARTUP_LINK: &str = "Campfire.lnk";
#[cfg(not(test))]
const STARTUP_APPROVAL: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";

/// A kernel object, scoped to the Windows session, independent of EXE/data paths.
pub struct InstanceGuard(HANDLE);
impl InstanceGuard {
    pub fn acquire() -> anyhow::Result<Option<Self>> {
        Self::acquire_named(INSTANCE_NAME, true)
    }
    pub(crate) fn acquire_for_update() -> anyhow::Result<Option<Self>> {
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
    #[cfg(test)]
    {
        // Test windows must not react to the production activation broadcast.
        let name = wide(std::ffi::OsStr::new(&format!(
            "Campfire.Test.Activate.{}",
            std::process::id()
        )));
        unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
    }
    #[cfg(not(test))]
    {
        activation_message()
    }
}

#[derive(Clone, Copy)]
pub enum DesktopAction {
    Show,
    Exit,
    ToggleStartup,
}
struct CallbackState {
    sender: mpsc::Sender<DesktopAction>,
    context: eframe::egui::Context,
    taskbar_created: u32,
    activation: u32,
    icon_data: NOTIFYICONDATAW,
}
impl CallbackState {
    fn send(&self, window: HWND, action: DesktopAction) {
        if self.sender.send(action).is_err() {
            return;
        }
        // Wake the native loop after the popup has returned. A viewport close
        // command alone needs another egui pass, which can wait while hidden.
        if matches!(action, DesktopAction::Exit) {
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        self.context
            .request_repaint_of(eframe::egui::ViewportId::ROOT);
    }
}
/// The callback and its state live on the GUI thread. Drop removes the subclass
/// before releasing the boxed state, so Windows never retains a dangling pointer.
pub struct DesktopIntegration {
    window: HWND,
    state: Box<CallbackState>,
    receiver: mpsc::Receiver<DesktopAction>,
    balloon_icon: Cell<HICON>,
}
impl DesktopIntegration {
    pub fn new(
        window: &impl HasWindowHandle,
        context: &eframe::egui::Context,
    ) -> anyhow::Result<Self> {
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            anyhow::bail!("Не найдено окно Windows");
        };
        let window = HWND(handle.hwnd.get() as *mut _);
        let executable = std::env::current_exe()?;
        let executable_wide = wide(executable.as_os_str());
        let icon = unsafe { ExtractIconW(None, PCWSTR(executable_wide.as_ptr()), 0) };
        anyhow::ensure!(
            !icon.is_invalid() && icon.0 as usize != 1,
            "Не удалось загрузить значок Campfire"
        );
        let mut icon_data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY_MESSAGE,
            hIcon: icon,
            ..Default::default()
        };
        for (destination, source) in icon_data.szTip.iter_mut().zip(
            if cfg!(test) {
                "Campfire · проверка"
            } else {
                "Campfire"
            }
            .encode_utf16(),
        ) {
            *destination = source;
        }
        let (sender, receiver) = mpsc::channel();
        let state = Box::new(CallbackState {
            sender,
            context: context.clone(),
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            activation: window_activation_message(),
            icon_data,
        });
        let pointer = (&*state as *const CallbackState) as usize;
        if !unsafe { SetWindowSubclass(window, Some(window_callback), SUBCLASS_ID, pointer) }
            .as_bool()
        {
            unsafe {
                let _ = DestroyIcon(icon);
            }
            anyhow::bail!("Не удалось подключить меню трея");
        }
        let integration = Self {
            window,
            state,
            receiver,
            balloon_icon: Cell::default(),
        };
        anyhow::ensure!(
            unsafe { Shell_NotifyIconW(NIM_ADD, &integration.state.icon_data) }.as_bool(),
            "Не удалось добавить значок в трей"
        );
        Ok(integration)
    }
    pub fn actions(&self) -> Vec<DesktopAction> {
        self.receiver.try_iter().collect()
    }

    pub(crate) fn can_minimize(&self) -> bool {
        true
    }

    #[cfg(test)]
    pub(crate) fn show_fixture_menu(&self) {
        unsafe {
            show_menu(self.window, &self.state);
        }
    }

    #[cfg(test)]
    pub(crate) fn request_fixture_exit(&self) {
        self.state.send(self.window, DesktopAction::Exit);
    }

    pub(crate) fn is_focused(&self) -> bool {
        unsafe { GetForegroundWindow() == self.window }
    }

    pub(crate) fn notify_with_avatar(
        &self,
        title: &str,
        body: &str,
        avatar: Option<&image::RgbaImage>,
    ) -> bool {
        if let Some(avatar) = avatar {
            // Keep the cached pixels so the Windows notification can scale
            // them once to its actual display size.
            if let Ok(icon) = avatar_icon(avatar)
                && self.show_balloon(title, body, icon)
            {
                return true;
            }

            // Some Shell versions require the system's large icon dimensions.
            let width = unsafe { GetSystemMetrics(SM_CXICON) }.clamp(16, 256) as u32;
            let height = unsafe { GetSystemMetrics(SM_CYICON) }.clamp(16, 256) as u32;
            let resized = image::imageops::resize(
                avatar,
                width,
                height,
                image::imageops::FilterType::Lanczos3,
            );
            if let Ok(icon) = avatar_icon(&resized)
                && self.show_balloon(title, body, icon)
            {
                return true;
            }
        }
        self.show_balloon(title, body, HICON::default())
    }

    fn show_balloon(&self, title: &str, body: &str, icon: HICON) -> bool {
        let mut data = self.state.icon_data;
        data.hBalloonIcon = if icon.is_invalid() { data.hIcon } else { icon };
        data.uFlags = NIF_INFO | NIF_REALTIME;
        // Explorer expects a large icon when hBalloonIcon is supplied.
        data.dwInfoFlags = NIIF_NOSOUND | NIIF_USER | NIIF_LARGE_ICON;
        notification_text(&mut data.szInfoTitle, title);
        notification_text(&mut data.szInfo, body);
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool() {
            release_balloon_icon(self.balloon_icon.replace(icon));
            true
        } else {
            release_balloon_icon(icon);
            false
        }
    }

    pub(crate) fn dismiss_notification(&self) {
        let mut data = self.state.icon_data;
        data.uFlags = NIF_INFO;
        data.szInfo.fill(0);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
        release_balloon_icon(self.balloon_icon.take());
    }
}

fn release_balloon_icon(icon: HICON) {
    if !icon.is_invalid() {
        let _ = unsafe { DestroyIcon(icon) };
    }
}

fn avatar_icon(avatar: &image::RgbaImage) -> windows::core::Result<HICON> {
    let (width, height) = avatar.dimensions();
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    let mask_stride = width.div_ceil(16) as usize * 2;
    let mut mask = vec![0u8; mask_stride * height as usize];
    for (column, row, pixel) in avatar.enumerate_pixels() {
        let [red, green, blue, alpha] = pixel.0;
        let premultiply = |channel: u8| (u16::from(channel) * u16::from(alpha) / 255) as u8;
        bgra.extend([
            premultiply(blue),
            premultiply(green),
            premultiply(red),
            alpha,
        ]);
        if alpha == 0 {
            mask[row as usize * mask_stride + column as usize / 8] |= 0x80 >> (column % 8);
        }
    }
    // Both scan-line buffers stay alive until CreateIcon copies their pixels.
    unsafe {
        CreateIcon(
            None,
            width as i32,
            height as i32,
            1,
            32,
            mask.as_ptr(),
            bgra.as_ptr(),
        )
    }
}

fn notification_text(destination: &mut [u16], text: &str) {
    destination.fill(0);
    let mut used = 0;
    for character in text.chars().filter(|character| !character.is_control()) {
        let mut units = [0; 2];
        let encoded = character.encode_utf16(&mut units);
        if used + encoded.len() >= destination.len() {
            break;
        }
        destination[used..used + encoded.len()].copy_from_slice(encoded);
        used += encoded.len();
    }
}
impl Drop for DesktopIntegration {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.window, Some(window_callback), SUBCLASS_ID);
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.state.icon_data);
            let _ = DestroyIcon(self.state.icon_data.hIcon);
        }
        release_balloon_icon(self.balloon_icon.take());
    }
}
unsafe extern "system" fn window_callback(
    window: HWND,
    message: u32,
    word: WPARAM,
    parameter: LPARAM,
    _subclass: usize,
    reference: usize,
) -> LRESULT {
    // The owning DesktopIntegration keeps this allocation alive until removal.
    let state = unsafe { &*(reference as *const CallbackState) };
    if let Some(result) = unsafe { tray_menu::handle_message(message, parameter, &state.context) } {
        return result;
    }
    if message == state.activation {
        state.send(window, DesktopAction::Show);
        return LRESULT(0);
    }
    if message == state.taskbar_created {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &state.icon_data);
        }
    }
    if message == TRAY_MESSAGE {
        match parameter.0 as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => state.send(window, DesktopAction::Show),
            WM_RBUTTONUP | WM_CONTEXTMENU => unsafe {
                show_menu(window, state);
            },
            _ => {}
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(window, message, word, parameter) }
}
unsafe fn show_menu(window: HWND, state: &CallbackState) {
    if let Some(action) = unsafe { tray_menu::show(window, &state.context) } {
        state.send(window, action);
    }
}

fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    value.encode_wide().chain(Some(0)).collect()
}
#[cfg(test)]
fn startup_link() -> anyhow::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Нет папки тестовой сборки"))?;
    Ok(directory
        .join("DataCampfire/Settings/TestStartup")
        .join(STARTUP_LINK))
}
#[cfg(not(test))]
fn startup_link() -> anyhow::Result<PathBuf> {
    let roaming = std::env::var_os("APPDATA")
        .ok_or_else(|| anyhow::anyhow!("Не найдена системная папка автозагрузки"))?;
    Ok(PathBuf::from(roaming)
        .join(r"Microsoft\Windows\Start Menu\Programs\Startup")
        .join(STARTUP_LINK))
}
#[cfg(test)]
pub fn startup_enabled() -> bool {
    startup_link().is_ok_and(|path| path.is_file())
}
#[cfg(not(test))]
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
        #[cfg(test)]
        shortcut.set_arguments(Some(
            "--exact isolated_portable_ui_fixture --ignored --nocapture".into(),
        ));
        shortcut.create_lnk(&link)?;
        #[cfg(not(test))]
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
    fn notification_buffers_are_terminated_without_split_surrogates_or_control_characters() {
        let mut buffer = [0xffff; 6];
        notification_text(&mut buffer, "a🔥🔥🔥");
        assert_eq!(String::from_utf16(&buffer[..5]).unwrap(), "a🔥🔥");
        assert_eq!(buffer[5], 0);
        let mut small = [0xffff; 2];
        notification_text(&mut small, "🔥");
        assert_eq!(small, [0, 0]);
        notification_text(&mut buffer, "\nа\0б\r");
        assert_eq!(String::from_utf16(&buffer[..2]).unwrap(), "аб");
        assert!(buffer[2..].iter().all(|unit| *unit == 0));
        notification_text(&mut [], "test");
    }

    #[test]
    fn session_lock_rejects_a_second_copy_until_first_exits() {
        let name = wide(std::ffi::OsStr::new(&format!(
            "Local\\Campfire.Test.{}",
            crate::networking::room::random_id()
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
