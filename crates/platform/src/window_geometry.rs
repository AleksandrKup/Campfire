use campfire_application::desktop::window_geometry::{Geometry, NativePlacement};
use raw_window_handle::RawWindowHandle;
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GetWindowPlacement, IsIconic, SW_SHOWMAXIMIZED, SW_SHOWNORMAL, SetWindowPlacement,
        WINDOWPLACEMENT,
    },
};

#[derive(Default)]
pub struct DesktopPlacement;

impl NativePlacement for DesktopPlacement {
    fn restore(&self, handle: RawWindowHandle, geometry: Geometry) {
        let Some(window) = hwnd(handle) else {
            return;
        };
        let [left, top, right, bottom] = geometry.normal_bounds;
        let placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            showCmd: if geometry.maximized {
                SW_SHOWMAXIMIZED.0
            } else {
                SW_SHOWNORMAL.0
            } as u32,
            rcNormalPosition: RECT {
                left,
                top,
                right,
                bottom,
            },
            ..Default::default()
        };
        // The Iced callback borrows the live HWND on its owning thread.
        if let Err(error) = unsafe { SetWindowPlacement(window, &placement) } {
            eprintln!("window placement: {error}");
        }
    }

    fn capture(&self, handle: RawWindowHandle) -> Option<Geometry> {
        let window = hwnd(handle)?;
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // Minimized geometry must never replace the last normal state.
        if unsafe { IsIconic(window) }.as_bool() {
            return None;
        }
        unsafe { GetWindowPlacement(window, &mut placement) }.ok()?;
        let bounds = placement.rcNormalPosition;
        Geometry::new(
            [bounds.left, bounds.top, bounds.right, bounds.bottom],
            placement.showCmd == SW_SHOWMAXIMIZED.0 as u32,
        )
    }
}

fn hwnd(handle: RawWindowHandle) -> Option<HWND> {
    match handle {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}
