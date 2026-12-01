use super::{color, high_contrast};
use campfire_application::desktop::{DesktopPalette, TrayEvent, TrayLabels};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        UI::{
            Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_CHECKED, ODS_SELECTED, ODT_MENU},
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const ITEM_MARKER: usize = 0x4346_4D4E;
const OPEN: u32 = 1;
const STARTUP: u32 = 2;
const EXIT: u32 = 3;
const DIVIDER: u32 = 4;

struct Popup {
    handle: HMENU,
    background: HBRUSH,
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.handle);
            if !self.background.is_invalid() {
                let _ = DeleteObject(self.background.into());
            }
        }
    }
}

fn label(item: u32, labels: TrayLabels) -> &'static str {
    match item {
        OPEN => labels.open,
        STARTUP => labels.startup,
        EXIT => labels.exit,
        _ => "",
    }
}

pub(super) fn show(
    window: HWND,
    position: Option<WPARAM>,
    startup: bool,
    labels: TrayLabels,
    palette: Option<DesktopPalette>,
) -> Option<TrayEvent> {
    let palette = palette.filter(|_| !high_contrast());
    unsafe {
        let handle = CreatePopupMenu().ok()?;
        let menu = Popup {
            handle,
            background: palette
                .map_or_else(HBRUSH::default, |value| CreateSolidBrush(color(value.menu))),
        };
        let styled = !menu.background.is_invalid()
            && SetMenuInfo(
                handle,
                &MENUINFO {
                    cbSize: size_of::<MENUINFO>() as u32,
                    fMask: MIM_BACKGROUND,
                    hbrBack: menu.background,
                    ..Default::default()
                },
            )
            .is_ok();
        for (index, item) in [OPEN, STARTUP, DIVIDER, EXIT].into_iter().enumerate() {
            let text: Vec<_> = label(item, labels).encode_utf16().chain([0]).collect();
            let kind = if item == DIVIDER {
                MF_SEPARATOR
            } else {
                MF_STRING
            };
            let checked = if item == STARTUP && startup {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            AppendMenuW(handle, kind | checked, item as usize, PCWSTR(text.as_ptr())).ok()?;
            if styled {
                let kind = if item == DIVIDER {
                    MFT_SEPARATOR
                } else {
                    MFT_STRING
                };
                // Keep the native label for accessibility and keyboard navigation.
                SetMenuItemInfoW(
                    handle,
                    index as u32,
                    true,
                    &MENUITEMINFOW {
                        cbSize: size_of::<MENUITEMINFOW>() as u32,
                        fMask: MIIM_FTYPE | MIIM_DATA | MIIM_ID,
                        fType: kind | MFT_OWNERDRAW,
                        wID: item,
                        dwItemData: ITEM_MARKER,
                        ..Default::default()
                    },
                )
                .ok()?;
            }
        }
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
            menu.handle,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            window,
            None,
        );
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        match selected.0 as u32 {
            OPEN => Some(TrayEvent::Show),
            STARTUP => Some(TrayEvent::ToggleStartup),
            EXIT => Some(TrayEvent::Exit),
            _ => None,
        }
    }
}

pub(super) unsafe fn draw_message(
    window: HWND,
    message: u32,
    parameter: LPARAM,
    labels: TrayLabels,
    palette: DesktopPalette,
) -> Option<LRESULT> {
    if parameter.0 == 0 {
        return None;
    }
    let dpi = unsafe { GetDpiForWindow(window) }.max(96) as i32;
    let pixels = |dips: i32| (dips * dpi + 48) / 96;
    match message {
        WM_MEASUREITEM => {
            let item = unsafe { &mut *(parameter.0 as *mut MEASUREITEMSTRUCT) };
            if item.CtlType != ODT_MENU || item.itemData != ITEM_MARKER {
                return None;
            }
            item.itemWidth = pixels(250) as u32;
            item.itemHeight = pixels(if item.itemID == DIVIDER { 10 } else { 34 }) as u32;
        }
        WM_DRAWITEM => {
            let item = unsafe { &*(parameter.0 as *const DRAWITEMSTRUCT) };
            if item.CtlType != ODT_MENU || item.itemData != ITEM_MARKER {
                return None;
            }
            unsafe { draw_item(item, pixels, labels, palette) };
        }
        _ => return None,
    }
    Some(LRESULT(1))
}

unsafe fn draw_item(
    item: &DRAWITEMSTRUCT,
    pixels: impl Fn(i32) -> i32,
    labels: TrayLabels,
    palette: DesktopPalette,
) {
    let selected = item.itemID != DIVIDER && item.itemState.0 & ODS_SELECTED.0 != 0;
    unsafe {
        fill(
            item.hDC,
            &item.rcItem,
            if selected {
                palette.hover
            } else {
                palette.menu
            },
        );
        let inset = pixels(10);
        if item.itemID == DIVIDER {
            let middle = (item.rcItem.top + item.rcItem.bottom) / 2;
            fill(
                item.hDC,
                &RECT {
                    left: item.rcItem.left + inset,
                    right: item.rcItem.right - inset,
                    top: middle,
                    bottom: middle + pixels(1),
                },
                palette.divider,
            );
            return;
        }
        let saved = SaveDC(item.hDC);
        if saved == 0 {
            return;
        }
        let font = CreateFontW(
            -pixels(14),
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
        if !font.is_invalid() {
            SelectObject(item.hDC, font.into());
        }
        SetBkMode(item.hDC, TRANSPARENT);
        SetTextColor(
            item.hDC,
            color(if item.itemID == EXIT {
                palette.danger
            } else {
                palette.text
            }),
        );
        let mut label_bounds = RECT {
            left: item.rcItem.left + pixels(33),
            right: item.rcItem.right - inset,
            ..item.rcItem
        };
        DrawTextW(
            item.hDC,
            &mut label(item.itemID, labels)
                .encode_utf16()
                .collect::<Vec<_>>(),
            &mut label_bounds,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if item.itemID == STARTUP && item.itemState.0 & ODS_CHECKED.0 != 0 {
            let mut check_bounds = RECT {
                left: item.rcItem.left + inset,
                right: label_bounds.left - pixels(4),
                ..item.rcItem
            };
            SetTextColor(item.hDC, color(palette.accent));
            DrawTextW(
                item.hDC,
                &mut [0x2713],
                &mut check_bounds,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER,
            );
        }
        let _ = RestoreDC(item.hDC, saved);
        if !font.is_invalid() {
            let _ = DeleteObject(font.into());
        }
    }
}

unsafe fn fill(device: HDC, area: &RECT, rgb: [u8; 3]) {
    unsafe {
        let brush = CreateSolidBrush(color(rgb));
        if !brush.is_invalid() {
            FillRect(device, area, brush);
            let _ = DeleteObject(brush.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;

    #[test]
    fn native_menu_draws_normal_and_selected_surfaces_from_the_palette() {
        let palette = DesktopPalette {
            caption: [15, 20, 30],
            menu: [25, 30, 40],
            hover: [52, 60, 74],
            divider: [70, 75, 80],
            text: [245; 3],
            accent: [155, 194, 255],
            danger: [255, 154, 162],
        };
        let labels = TrayLabels {
            open: "Open Campfire",
            startup: "Start with Windows",
            exit: "Exit Campfire",
            fixture_title: "Campfire test",
        };
        let bitmap_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 250,
                biHeight: -34,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let (normal, selected) = unsafe {
            let device = CreateCompatibleDC(None);
            let mut pixels = ptr::null_mut();
            let bitmap = CreateDIBSection(
                Some(device),
                &bitmap_info,
                DIB_RGB_COLORS,
                &mut pixels,
                None,
                0,
            )
            .expect("32-bit test surface");
            let previous = SelectObject(device, bitmap.into());
            let mut item = DRAWITEMSTRUCT {
                hDC: device,
                rcItem: RECT {
                    left: 0,
                    top: 0,
                    right: 250,
                    bottom: 34,
                },
                itemID: OPEN,
                ..Default::default()
            };
            draw_item(&item, |size| size, labels, palette);
            let normal = GetPixel(device, 2, 2);
            item.itemState = ODS_SELECTED;
            draw_item(&item, |size| size, labels, palette);
            let selected = GetPixel(device, 2, 2);
            SelectObject(device, previous);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(device);
            (normal, selected)
        };
        assert_eq!(normal, color(palette.menu));
        assert_eq!(selected, color(palette.hover));
    }
}
