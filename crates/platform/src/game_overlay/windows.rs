use raw_window_handle::RawWindowHandle;
use std::cell::Cell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
    },
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, HTCAPTION, HTTRANSPARENT, MA_NOACTIVATE,
            STYLESTRUCT, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
            SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOWPOS, WM_MOUSEACTIVATE, WM_NCDESTROY,
            WM_NCHITTEST, WM_STYLECHANGING, WM_WINDOWPOSCHANGING, WS_EX_NOACTIVATE,
        },
    },
};

const SUBCLASS_ID: usize = 0x43464f56;

pub(super) fn prepare(handle: RawWindowHandle, header_height: f32) -> anyhow::Result<f32> {
    let RawWindowHandle::Win32(handle) = handle else {
        anyhow::bail!("Нет окна Windows для оверлея");
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    let scale = dpi_scale(window);
    let header_pixels = header_height * scale;
    // Iced runs this on the owning window thread, as required by SetWindowSubclass.
    unsafe {
        let mut reference = 0;
        if GetWindowSubclass(window, Some(procedure), SUBCLASS_ID, Some(&mut reference)).as_bool() {
            (*(reference as *const Cell<f32>)).set(header_pixels);
        } else {
            let state = Box::new(Cell::new(header_pixels));
            let reference = Box::into_raw(state);
            if !SetWindowSubclass(window, Some(procedure), SUBCLASS_ID, reference as usize)
                .as_bool()
            {
                drop(Box::from_raw(reference));
                anyhow::bail!("Не удалось настроить окно оверлея");
            }
        }
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        if style & WS_EX_NOACTIVATE.0 as isize == 0 {
            SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_NOACTIVATE.0 as isize);
        }
    }
    let mut bounds = RECT::default();
    unsafe { GetWindowRect(window, &mut bounds)? };
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    anyhow::ensure!(
        unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool(),
        "Не удалось определить рабочую область оверлея"
    );
    let area = info.rcWork;
    let left = bounds.left.clamp(
        area.left,
        (area.right - (bounds.right - bounds.left)).max(area.left),
    );
    let top = bounds.top.clamp(
        area.top,
        (area.bottom - (bounds.bottom - bounds.top)).max(area.top),
    );
    if (left, top) != (bounds.left, bounds.top) {
        unsafe {
            SetWindowPos(
                window,
                None,
                left,
                top,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
            )?
        };
    }
    Ok((area.bottom - area.top) as f32 / scale)
}

pub(super) fn set_visibility(handle: RawWindowHandle, visible: bool) {
    if let RawWindowHandle::Win32(handle) = handle {
        let window = HWND(handle.hwnd.get() as *mut _);
        // Calling Winit's generic show operation can re-activate a previously shown window.
        unsafe {
            let _ = ShowWindow(window, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

fn dpi_scale(window: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(window) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    word: WPARAM,
    parameter: LPARAM,
    _: usize,
    reference: usize,
) -> LRESULT {
    // The subclass owns this allocation from installation through WM_NCDESTROY.
    let state = reference as *mut Cell<f32>;
    match message {
        WM_NCDESTROY => unsafe {
            let _ = RemoveWindowSubclass(window, Some(procedure), SUBCLASS_ID);
            drop(Box::from_raw(state));
        },
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_STYLECHANGING if word.0 as isize == GWL_EXSTYLE.0 as isize && parameter.0 != 0 => unsafe {
            (*(parameter.0 as *mut STYLESTRUCT)).styleNew |= WS_EX_NOACTIVATE.0;
        },
        WM_WINDOWPOSCHANGING if parameter.0 != 0 => unsafe {
            (*(parameter.0 as *mut WINDOWPOS)).flags |= SWP_NOACTIVATE;
        },
        WM_NCHITTEST => {
            let mut point = POINT {
                x: i32::from(parameter.0 as i16),
                y: i32::from((parameter.0 >> 16) as i16),
            };
            if unsafe { ScreenToClient(window, &mut point) }.as_bool()
                && point.y >= 0
                && (point.y as f32) < unsafe { (*state).get() }
            {
                return LRESULT(HTCAPTION as isize);
            }
            return LRESULT(HTTRANSPARENT as isize);
        }
        _ => {}
    }
    unsafe { DefSubclassProc(window, message, word, parameter) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroIsize;
    use windows::{
        Win32::{
            Graphics::Gdi::ClientToScreen,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, IsWindowVisible, SendMessageW, WINDOW_EX_STYLE,
                WS_POPUP,
            },
        },
        core::w,
    };

    struct TestWindow(HWND);

    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    #[test]
    #[ignore = "Requires a Windows desktop session and creates its own overlay window"]
    fn caption_drags_and_body_passes_through_after_hide_and_show() {
        let window = TestWindow(
            unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!("Campfire overlay hit-test fixture"),
                    WS_POPUP,
                    100,
                    100,
                    284,
                    180,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .unwrap(),
        );
        let handle = RawWindowHandle::Win32(raw_window_handle::Win32WindowHandle::new(
            NonZeroIsize::new(window.0.0 as isize).unwrap(),
        ));
        prepare(handle, 32.0).unwrap();
        let hit = |client_y: i32| {
            let mut point = POINT { x: 20, y: client_y };
            assert!(unsafe { ClientToScreen(window.0, &mut point) }.as_bool());
            let position = u32::from(point.x as u16) | (u32::from(point.y as u16) << 16);
            unsafe {
                SendMessageW(
                    window.0,
                    WM_NCHITTEST,
                    None,
                    Some(LPARAM(position as isize)),
                )
            }
            .0
        };
        for _ in 0..2 {
            set_visibility(handle, true);
            assert!(unsafe { IsWindowVisible(window.0) }.as_bool());
            assert_eq!(hit(10), HTCAPTION as isize);
            assert_eq!(
                hit((64.0 * dpi_scale(window.0)) as i32),
                HTTRANSPARENT as isize
            );
            assert_ne!(
                unsafe { GetWindowLongPtrW(window.0, GWL_EXSTYLE) } & WS_EX_NOACTIVATE.0 as isize,
                0
            );
            set_visibility(handle, false);
            assert!(!unsafe { IsWindowVisible(window.0) }.as_bool());
        }
    }
}
