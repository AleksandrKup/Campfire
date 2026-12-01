#[path = "windows/menu.rs"]
mod menu;

use super::{State, TrayEvent};
use campfire_application::desktop::DesktopPalette;
use raw_window_handle::RawWindowHandle;
use std::{cell::Cell, os::windows::ffi::OsStrExt, sync::Arc};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Dwm::{
            DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DwmSetWindowAttribute,
        },
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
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
pub(super) fn apply_caption(handle: RawWindowHandle, palette: DesktopPalette) {
    if let RawWindowHandle::Win32(handle) = handle {
        set_caption(HWND(handle.hwnd.get() as *mut _), palette);
    }
}

fn set_caption(window: HWND, palette: DesktopPalette) {
    const SYSTEM_COLOR: COLORREF = COLORREF(u32::MAX);
    let custom = !high_contrast();
    let dark = i32::from(custom);
    let caption = if custom {
        color(palette.caption)
    } else {
        SYSTEM_COLOR
    };
    let text = if custom {
        color(palette.text)
    } else {
        SYSTEM_COLOR
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of_val(&dark) as u32,
        );
        for (attribute, value) in [(DWMWA_CAPTION_COLOR, caption), (DWMWA_TEXT_COLOR, text)] {
            let _ = DwmSetWindowAttribute(
                window,
                attribute,
                (&raw const value).cast(),
                size_of_val(&value) as u32,
            );
        }
    }
}

fn color([red, green, blue]: [u8; 3]) -> COLORREF {
    COLORREF(u32::from_le_bytes([red, green, blue, 0]))
}

fn high_contrast() -> bool {
    let mut settings = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    (unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            settings.cbSize,
            Some((&raw mut settings).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    })
    .is_ok()
        && settings.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0
}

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
        } else if message == WM_SETTINGCHANGE && word.0 == SPI_SETHIGHCONTRAST.0 as usize {
            if let Some(palette) = *registration.shared.palette.borrow() {
                set_caption(window, palette);
            }
        } else if matches!(message, WM_MEASUREITEM | WM_DRAWITEM) {
            if let Some(palette) = *registration.shared.palette.borrow()
                && let Some(result) = unsafe {
                    menu::draw_message(
                        window,
                        message,
                        parameter,
                        registration.shared.labels(),
                        palette,
                    )
                }
            {
                return result;
            }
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
                    let palette = *shared.palette.borrow();
                    if let Some(event) =
                        menu::show(window, position, shared.startup(), shared.labels(), palette)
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
