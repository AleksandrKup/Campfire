use crate::localization::tr;
use eframe::egui;
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint, ScreenToClient,
        },
        System::Threading::GetCurrentThreadId,
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                EnumThreadWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowTextW, HTCAPTION,
                MA_NOACTIVATE, SWP_NOACTIVATE, SetWindowLongPtrW, WINDOWPOS, WM_MOUSEACTIVATE,
                WM_NCDESTROY, WM_NCHITTEST, WM_WINDOWPOSCHANGING, WS_EX_NOACTIVATE,
            },
        },
    },
    core::BOOL,
};

const SUBCLASS_ID: usize = 0x43464f56;

pub(super) fn work_area(bounds: egui::Rect) -> egui::Rect {
    let center = bounds.center();
    let monitor = unsafe {
        MonitorFromPoint(
            POINT {
                x: center.x as i32,
                y: center.y as i32,
            },
            MONITOR_DEFAULTTONULL,
        )
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        let area = info.rcWork;
        return egui::Rect::from_min_max(
            egui::pos2(area.left as f32, area.top as f32),
            egui::pos2(area.right as f32, area.bottom as f32),
        );
    }
    bounds
}

struct State {
    destroyed: Cell<bool>,
    non_activating: Cell<bool>,
    drag_region: Cell<Option<egui::Rect>>,
    #[cfg(test)]
    hit_tests: Cell<usize>,
    #[cfg(test)]
    caption_hits: Cell<usize>,
}
struct Hook {
    window: HWND,
    state: Box<State>,
}
impl Drop for Hook {
    fn drop(&mut self) {
        // Windows also discards subclass records when its window is destroyed.
        let _ = unsafe { RemoveWindowSubclass(self.window, Some(procedure), SUBCLASS_ID) };
    }
}
thread_local! { static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) }; }

pub(super) fn window() -> Option<HWND> {
    unsafe extern "system" fn find(window: HWND, argument: LPARAM) -> BOOL {
        let mut title = [0_u16; 96];
        let length = unsafe { GetWindowTextW(window, &mut title) };
        if length > 0
            && String::from_utf16_lossy(&title[..length as usize]) == tr!(campfire_game_overlay)
        {
            // The pointer is valid for the synchronous enumeration below.
            unsafe {
                *(argument.0 as *mut Option<HWND>) = Some(window);
            }
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut found = None;
    // Only this UI thread's windows are considered, never another process.
    let _ = unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(find),
            LPARAM((&mut found as *mut Option<HWND>) as isize),
        )
    };
    found
}

fn configure(update: impl FnOnce(&Hook)) {
    let Some(window) = window() else {
        return;
    };
    HOOK.with_borrow_mut(|hook| {
        let installed = hook
            .as_ref()
            .is_some_and(|hook| hook.window == window && !hook.state.destroyed.get());
        if !installed {
            *hook = None;
            let candidate = Hook {
                window,
                state: Box::new(State {
                    destroyed: Cell::new(false),
                    non_activating: Cell::new(true),
                    drag_region: Cell::new(None),
                    #[cfg(test)]
                    hit_tests: Cell::new(0),
                    #[cfg(test)]
                    caption_hits: Cell::new(0),
                }),
            };
            let pointer = (&*candidate.state as *const State) as usize;
            if !unsafe { SetWindowSubclass(window, Some(procedure), SUBCLASS_ID, pointer) }
                .as_bool()
            {
                return;
            }
            *hook = Some(candidate);
        }
        if let Some(hook) = hook.as_ref() {
            update(hook);
        }
    });
}

pub(super) fn set_non_activating(enabled: bool) {
    configure(|hook| {
        hook.state.non_activating.set(enabled);
        if enabled {
            hook.state.drag_region.set(None);
        }
        let style = unsafe { GetWindowLongPtrW(hook.window, GWL_EXSTYLE) };
        let mask = WS_EX_NOACTIVATE.0 as isize;
        let updated = if enabled { style | mask } else { style & !mask };
        if updated != style {
            unsafe {
                SetWindowLongPtrW(hook.window, GWL_EXSTYLE, updated);
            }
        }
    });
}

/// Native caption hit-testing starts movement before a queued UI frame, including
/// a fast press/move/release that has already finished by the next egui update.
pub(super) fn set_drag_region(region: Option<egui::Rect>, pixels_per_point: f32) {
    configure(|hook| {
        hook.state.drag_region.set(region.map(|region| {
            egui::Rect::from_min_max(
                egui::pos2(
                    region.min.x * pixels_per_point,
                    region.min.y * pixels_per_point,
                ),
                egui::pos2(
                    region.max.x * pixels_per_point,
                    region.max.y * pixels_per_point,
                ),
            )
        }));
    });
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    word: WPARAM,
    argument: LPARAM,
    _identifier: usize,
    reference: usize,
) -> LRESULT {
    // The owning hook removes the subclass before releasing its boxed state.
    let state = unsafe { &*(reference as *const State) };
    if message == WM_NCDESTROY {
        // Keep the boxed state until the next update, but never reuse its hook
        // if Windows assigns this numeric handle to a newly created viewport.
        state.destroyed.set(true);
    }
    #[cfg(test)]
    if message == WM_NCHITTEST {
        state.hit_tests.set(state.hit_tests.get() + 1);
    }
    if state.non_activating.get() {
        if message == WM_MOUSEACTIVATE {
            return LRESULT(MA_NOACTIVATE as isize);
        }
        if message == WM_WINDOWPOSCHANGING && argument.0 != 0 {
            // Winit may rewrite extended styles during visibility changes.
            // Protect focus for those native position/show operations as well.
            unsafe {
                (*(argument.0 as *mut WINDOWPOS)).flags |= SWP_NOACTIVATE;
            }
        }
    } else if message == WM_NCHITTEST
        && let Some(region) = state.drag_region.get()
    {
        // Use this message's point, not the live cursor which may already have
        // moved by the time a fast queued drag is dispatched. Sign extension
        // preserves negative coordinates on monitors left/above the primary.
        let mut point = POINT {
            x: (argument.0 as u16 as i16) as i32,
            y: ((argument.0 >> 16) as u16 as i16) as i32,
        };
        if unsafe { ScreenToClient(window, &mut point) }.as_bool()
            && region.contains(egui::pos2(point.x as f32, point.y as f32))
        {
            #[cfg(test)]
            state.caption_hits.set(state.caption_hits.get() + 1);
            return LRESULT(HTCAPTION as isize);
        }
    }
    unsafe { DefSubclassProc(window, message, word, argument) }
}

#[cfg(test)]
pub(super) fn test_drag_caption(window: HWND) -> Option<bool> {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

    let region = HOOK.with_borrow(|hook| hook.as_ref()?.state.drag_region.get())?;
    let mut point = POINT {
        x: (region.right() - 3.0) as i32,
        y: region.center().y as i32,
    };
    if !unsafe { ClientToScreen(window, &mut point) }.as_bool() {
        return Some(false);
    }
    let coordinates = u32::from(point.x as u16) | (u32::from(point.y as u16) << 16);
    let result = unsafe {
        SendMessageW(
            window,
            WM_NCHITTEST,
            None,
            Some(LPARAM(coordinates as isize)),
        )
    };
    Some(result.0 == HTCAPTION as isize)
}

#[cfg(test)]
pub(super) fn diagnostic_state() -> String {
    HOOK.with_borrow(|hook| {
        hook.as_ref().map_or_else(
            || "not installed".into(),
            |hook| {
                format!(
                    "no_activate={}, header={:?}, hit_tests={}, caption_hits={}",
                    hook.state.non_activating.get(),
                    hook.state.drag_region.get(),
                    hook.state.hit_tests.get(),
                    hook.state.caption_hits.get()
                )
            },
        )
    })
}
