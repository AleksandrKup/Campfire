use super::{State, TrayEvent};
use raw_window_handle::RawWindowHandle;
use std::{cell::Cell, os::windows::ffi::OsStrExt, sync::Arc};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{
            Shell::{
                DefSubclassProc, ExtractIconW, GetWindowSubclass, NIF_ICON, NIF_MESSAGE,
                NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT,
                NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, RemoveWindowSubclass,
                SetWindowSubclass, Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const SUBCLASS_ID: usize = 0x4346_5452;
const TRAY_MESSAGE: u32 = WM_APP + 71;
const TRAY_ICON_ID: u32 = 0x4346;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const OPEN: usize = 1;
const STARTUP: usize = 2;
const EXIT: usize = 3;

struct Registration {
    shared: Arc<State>,
    icon: NOTIFYICONDATAW,
    taskbar_created: u32,
    version_four: Cell<bool>,
}

impl Registration {
    fn publish(&self) {
        let available = unsafe {
            Shell_NotifyIconW(NIM_ADD, &self.icon).as_bool()
                || Shell_NotifyIconW(NIM_MODIFY, &self.icon).as_bool()
        };
        self.version_four
            .set(available && unsafe { Shell_NotifyIconW(NIM_SETVERSION, &self.icon).as_bool() });
        self.shared.send(TrayEvent::Availability(available));
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.icon);
            let _ = DestroyIcon(self.icon.hIcon);
        }
    }
}

pub(super) fn attach(handle: RawWindowHandle, shared: Arc<State>) -> anyhow::Result<()> {
    let RawWindowHandle::Win32(handle) = handle else {
        anyhow::bail!("Нет окна Windows для системного трея");
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    if unsafe { GetWindowSubclass(window, Some(callback), SUBCLASS_ID, None) }.as_bool() {
        return Ok(());
    }
    let executable = std::env::current_exe()?;
    let path: Vec<_> = executable
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let icon = unsafe { ExtractIconW(None, PCWSTR(path.as_ptr()), 0) };
    anyhow::ensure!(
        !icon.is_invalid() && icon.0 as usize != 1,
        "Не удалось загрузить значок Campfire"
    );
    let mut icon_data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: TRAY_ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: TRAY_MESSAGE,
        hIcon: icon,
        ..Default::default()
    };
    icon_data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    let title = if cfg!(any(test, feature = "ui-fixture")) {
        shared.labels().fixture_title
    } else {
        "Campfire"
    };
    for (destination, source) in icon_data.szTip.iter_mut().zip(title.encode_utf16()) {
        *destination = source;
    }
    let registration = Box::new(Registration {
        shared,
        icon: icon_data,
        version_four: Cell::new(false),
        taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
    });
    let reference = Box::into_raw(registration);
    // The subclass owns the allocation until WM_NCDESTROY on the Iced thread.
    if !unsafe { SetWindowSubclass(window, Some(callback), SUBCLASS_ID, reference as usize) }
        .as_bool()
    {
        drop(unsafe { Box::from_raw(reference) });
        anyhow::bail!("Не удалось подключить системный трей");
    }
    unsafe { (*reference).publish() };
    Ok(())
}

unsafe extern "system" fn callback(
    window: HWND,
    message: u32,
    word: WPARAM,
    parameter: LPARAM,
    _: usize,
    reference: usize,
) -> LRESULT {
    let registration = reference as *mut Registration;
    if message == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(window, Some(callback), SUBCLASS_ID);
            drop(Box::from_raw(registration));
        }
    } else {
        let registration = unsafe { &*registration };
        if registration.taskbar_created != 0 && message == registration.taskbar_created {
            registration.publish();
        } else if message == TRAY_MESSAGE {
            let modern = registration.version_four.get();
            let notification = u32::from(parameter.0 as u16);
            match notification {
                NIN_SELECT | NIN_KEYSELECT => registration.shared.send(TrayEvent::Show),
                WM_LBUTTONUP if !modern => registration.shared.send(TrayEvent::Show),
                WM_CONTEXTMENU | WM_RBUTTONUP if (notification == WM_CONTEXTMENU) == modern => {
                    // TrackPopupMenu dispatches nested messages. Keep only the shared
                    // event sender alive across that call.
                    let shared = registration.shared.clone();
                    let position = modern.then_some(word);
                    if let Some(event) =
                        show_menu(window, position, shared.startup(), shared.labels())
                    {
                        shared.send(event);
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(window, message, word, parameter) }
}

struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

fn show_menu(
    window: HWND,
    position: Option<WPARAM>,
    startup: bool,
    labels: super::TrayLabels,
) -> Option<TrayEvent> {
    let wide = |label: &str| label.encode_utf16().chain([0]).collect::<Vec<_>>();
    let open = wide(labels.open);
    let start = wide(labels.startup);
    let exit = wide(labels.exit);
    unsafe {
        let menu = Menu(CreatePopupMenu().ok()?);
        AppendMenuW(menu.0, MF_STRING, OPEN, PCWSTR(open.as_ptr())).ok()?;
        AppendMenuW(
            menu.0,
            MF_STRING | if startup { MF_CHECKED } else { MF_UNCHECKED },
            STARTUP,
            PCWSTR(start.as_ptr()),
        )
        .ok()?;
        AppendMenuW(menu.0, MF_SEPARATOR, 0, PCWSTR::null()).ok()?;
        AppendMenuW(menu.0, MF_STRING, EXIT, PCWSTR(exit.as_ptr())).ok()?;
        let point = match position {
            Some(position) if position.0 != usize::MAX && position.0 != 0xFFFF_FFFF => POINT {
                x: i32::from(position.0 as i16),
                y: i32::from((position.0 >> 16) as i16),
            },
            _ => {
                let mut point = POINT::default();
                GetCursorPos(&mut point).ok()?;
                point
            }
        };
        let _ = SetForegroundWindow(window);
        let selected = TrackPopupMenu(
            menu.0,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            window,
            None,
        );
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        match selected.0 as usize {
            OPEN => Some(TrayEvent::Show),
            STARTUP => Some(TrayEvent::ToggleStartup),
            EXIT => Some(TrayEvent::Exit),
            _ => None,
        }
    }
}
