use super::{DesktopAction, startup_enabled};
use crate::ui::theme;
use eframe::egui;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        UI::{
            Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_CHECKED, ODS_SELECTED, ODT_MENU},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const ITEM_MARKER: usize = 0x43464D4E;
const ITEMS: [(u32, &str); 4] = [
    (1, "Открыть Campfire"),
    (3, "Запускать с Windows"),
    (4, ""),
    (2, "Выйти из Campfire"),
];

struct PopupMenu {
    handle: HMENU,
    background: HBRUSH,
}
impl Drop for PopupMenu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.handle);
            let _ = DeleteObject(self.background.into());
        }
    }
}

fn color(value: egui::Color32) -> COLORREF {
    COLORREF(u32::from(value.r()) | (u32::from(value.g()) << 8) | (u32::from(value.b()) << 16))
}

pub(super) unsafe fn show(window: HWND, context: &egui::Context) -> Option<DesktopAction> {
    let handle = unsafe { CreatePopupMenu() }.ok()?;
    let menu = PopupMenu {
        handle,
        background: unsafe { CreateSolidBrush(color(theme::background_color())) },
    };
    unsafe {
        let info = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND,
            hbrBack: menu.background,
            ..Default::default()
        };
        let _ = SetMenuInfo(handle, &info);
        for (identifier, label) in ITEMS {
            let text: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
            // Preserve native menu text for keyboard access and accessibility.
            let flags = MF_STRING
                | if identifier == 3 && startup_enabled() {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
            let _ = AppendMenuW(
                handle,
                flags,
                identifier as usize,
                windows::core::PCWSTR(text.as_ptr()),
            );
            let info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_DATA,
                fType: MFT_OWNERDRAW
                    | if identifier == 4 {
                        MFT_SEPARATOR
                    } else {
                        MFT_STRING
                    },
                dwItemData: ITEM_MARKER,
                ..Default::default()
            };
            let _ = SetMenuItemInfoW(handle, identifier, false, &info);
        }
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let _ = SetForegroundWindow(window);
        context.request_repaint();
        let selected = TrackPopupMenu(
            handle,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            window,
            None,
        );
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        match selected.0 {
            1 => Some(DesktopAction::Show),
            2 => Some(DesktopAction::Exit),
            3 => Some(DesktopAction::ToggleStartup),
            _ => None,
        }
    }
}

pub(super) unsafe fn handle_message(
    message: u32,
    parameter: LPARAM,
    context: &egui::Context,
) -> Option<LRESULT> {
    if parameter.0 == 0 {
        return None;
    }
    if message == WM_MEASUREITEM {
        let item = unsafe { &mut *(parameter.0 as *mut MEASUREITEMSTRUCT) };
        if item.CtlType == ODT_MENU && item.itemData == ITEM_MARKER {
            let scale = context.pixels_per_point();
            item.itemWidth = (268.0 * scale).round() as u32;
            item.itemHeight = (if item.itemID == 4 { 10.0 } else { 40.0 } * scale).round() as u32;
            return Some(LRESULT(1));
        }
    } else if message == WM_DRAWITEM {
        let item = unsafe { &*(parameter.0 as *const DRAWITEMSTRUCT) };
        if item.CtlType == ODT_MENU && item.itemData == ITEM_MARKER {
            let scale = context.pixels_per_point();
            unsafe {
                draw_item(item, scale);
            }
            return Some(LRESULT(1));
        }
    }
    None
}

unsafe fn draw_item(item: &DRAWITEMSTRUCT, scale: f32) {
    let selected = item.itemState.0 & ODS_SELECTED.0 != 0 && item.itemID != 4;
    let background = if selected {
        theme::selection_surface_color()
    } else {
        theme::background_color()
    };
    unsafe {
        let brush = CreateSolidBrush(color(background));
        FillRect(item.hDC, &item.rcItem, brush);
        let _ = DeleteObject(brush.into());
        let inset = (12.0 * scale).round() as i32;
        if item.itemID == 4 {
            let brush = CreateSolidBrush(color(theme::border_color()));
            let middle = (item.rcItem.top + item.rcItem.bottom) / 2;
            FillRect(
                item.hDC,
                &RECT {
                    left: item.rcItem.left + inset,
                    right: item.rcItem.right - inset,
                    top: middle,
                    bottom: middle + (scale.round() as i32).max(1),
                },
                brush,
            );
            let _ = DeleteObject(brush.into());
            return;
        }
        let font = CreateFontW(
            -(15.0 * scale).round() as i32,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Segoe UI"),
        );
        let saved = SaveDC(item.hDC);
        if saved == 0 {
            let _ = DeleteObject(font.into());
            return;
        }
        SelectObject(item.hDC, font.into());
        SetBkMode(item.hDC, TRANSPARENT);
        SetTextColor(
            item.hDC,
            color(if item.itemID == 2 {
                theme::danger_color()
            } else {
                theme::text_color()
            }),
        );
        let mut rectangle = item.rcItem;
        rectangle.left += (38.0 * scale).round() as i32;
        rectangle.right -= inset;
        let label = ITEMS
            .iter()
            .find(|(identifier, _)| *identifier == item.itemID)
            .map(|(_, label)| *label)
            .unwrap_or("");
        let mut text: Vec<u16> = label.encode_utf16().collect();
        DrawTextW(
            item.hDC,
            &mut text,
            &mut rectangle,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if item.itemID == 3 && item.itemState.0 & ODS_CHECKED.0 != 0 {
            let mut check: Vec<u16> = "✓".encode_utf16().collect();
            rectangle.left = item.rcItem.left + inset;
            rectangle.right = item.rcItem.left + (34.0 * scale).round() as i32;
            SetTextColor(item.hDC, color(theme::accent_color()));
            DrawTextW(
                item.hDC,
                &mut check,
                &mut rectangle,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER,
            );
        }
        let _ = RestoreDC(item.hDC, saved);
        let _ = DeleteObject(font.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn unrelated_window_messages_do_not_reenter_the_locked_egui_context() {
        let (completion_sender, completion_receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let context = egui::Context::default();
            context.input_mut(|_| {
                // LPARAM is not a pointer for arbitrary Windows messages.
                assert!(unsafe { handle_message(WM_SIZE, LPARAM(1), &context) }.is_none());
                assert!(unsafe { handle_message(WM_MEASUREITEM, LPARAM(0), &context) }.is_none());
                let mut measurement = MEASUREITEMSTRUCT {
                    CtlType: ODT_MENU,
                    itemData: ITEM_MARKER + 1,
                    ..Default::default()
                };
                assert!(
                    unsafe {
                        handle_message(
                            WM_MEASUREITEM,
                            LPARAM((&mut measurement as *mut MEASUREITEMSTRUCT) as isize),
                            &context,
                        )
                    }
                    .is_none()
                );
                let drawing = DRAWITEMSTRUCT {
                    CtlType: ODT_MENU,
                    itemData: ITEM_MARKER + 1,
                    ..Default::default()
                };
                assert!(
                    unsafe {
                        handle_message(
                            WM_DRAWITEM,
                            LPARAM((&drawing as *const DRAWITEMSTRUCT) as isize),
                            &context,
                        )
                    }
                    .is_none()
                );
            });
            completion_sender.send(()).unwrap();
        });
        completion_receiver
            .recv_timeout(Duration::from_secs(3))
            .expect("Unrelated window messages tried to lock the egui context again");
        worker.join().unwrap();
    }
}
