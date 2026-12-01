use campfire_application::notifications::Delivery;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    num::NonZeroIsize,
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{
            DefSubclassProc, GetWindowSubclass, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_REALTIME,
            NIIF_LARGE_ICON, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIIF_USER, NIM_ADD, NIM_DELETE,
            NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK,
            NOTIFYICON_VERSION, NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            CreateIcon, DestroyIcon, GetSystemMetrics, HICON, ICON_BIG, IDI_APPLICATION, IsIconic,
            KillTimer, LoadIconW, PostMessageW, SM_CXICON, SM_CYICON, SW_RESTORE, SW_SHOW,
            SendMessageW, SetForegroundWindow, SetTimer, ShowWindow, WM_APP, WM_GETICON,
            WM_NCDESTROY, WM_TIMER,
        },
    },
};

const SUBCLASS_ID: usize = 0x4341_4D4E;
const WM_DELIVER: u32 = WM_APP + 0x464;
const WM_INDICATOR: u32 = WM_APP + 0x465;
const INDICATOR_TIMEOUT_MS: u32 = 15_000;

#[derive(Default)]
pub(super) struct Native {
    queue: Arc<Mutex<Queue>>,
}

#[derive(Default)]
struct Queue {
    window: Option<NonZeroIsize>,
    revision: u64,
    pending: Option<Delivery>,
}

struct Subscriber {
    queue: Arc<Mutex<Queue>>,
    open: Cell<bool>,
    indicator: Cell<Option<u32>>,
    balloon: Cell<Option<HICON>>,
}

impl Native {
    pub(super) fn attach(&self, window: &(impl HasWindowHandle + ?Sized)) -> anyhow::Result<()> {
        let handle = window
            .window_handle()
            .map_err(|error| anyhow::anyhow!("Не удалось получить дескриптор окна: {error}"))?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            anyhow::bail!("Не найдено окно Windows");
        };
        let window = native_window(handle.hwnd);
        // Iced calls this on the HWND thread. The subclass owns one Rc until WM_NCDESTROY.
        if unsafe { GetWindowSubclass(window, Some(callback), SUBCLASS_ID, None) }.as_bool() {
            return Ok(());
        }
        let reference = Rc::into_raw(Rc::new(Subscriber {
            queue: self.queue.clone(),
            open: Cell::new(true),
            indicator: Cell::new(None),
            balloon: Cell::new(None),
        }));
        if !unsafe { SetWindowSubclass(window, Some(callback), SUBCLASS_ID, reference as usize) }
            .as_bool()
        {
            // The subclass never took ownership of the reference.
            drop(unsafe { Rc::from_raw(reference) });
            anyhow::bail!("Не удалось подключить уведомления Windows");
        }
        let has_pending = {
            let mut queue = lock_queue(&self.queue);
            queue.window = Some(handle.hwnd);
            queue.pending.is_some()
        };
        if has_pending {
            post_delivery(handle.hwnd);
        }
        Ok(())
    }

    pub(super) async fn submit(&self, delivery: Delivery) {
        let window = {
            let mut queue = lock_queue(&self.queue);
            if delivery.revision <= queue.revision {
                return;
            }
            queue.revision = delivery.revision;
            queue.pending = Some(delivery);
            queue.window
        };
        if let Some(window) = window {
            post_delivery(window);
        }
    }
}

fn lock_queue(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn native_window(handle: NonZeroIsize) -> HWND {
    HWND(handle.get() as *mut _)
}

fn post_delivery(window: NonZeroIsize) {
    // PostMessage only wakes the HWND. Notification content stays in the local queue.
    let _ = unsafe {
        PostMessageW(
            Some(native_window(window)),
            WM_DELIVER,
            WPARAM(0),
            LPARAM(0),
        )
    };
}

unsafe extern "system" fn callback(
    window: HWND,
    message: u32,
    word: WPARAM,
    parameter: LPARAM,
    _subclass: usize,
    reference: usize,
) -> LRESULT {
    let reference = reference as *const Subscriber;
    // The installed subclass owns `reference`. Retain an invocation-local Rc
    // because synchronous Windows calls may reenter and remove the subclass.
    let state = unsafe {
        Rc::increment_strong_count(reference);
        Rc::from_raw(reference)
    };
    match message {
        WM_NCDESTROY => {
            state.open.set(false);
            {
                let mut queue = lock_queue(&state.queue);
                queue.window = None;
                queue.pending = None;
            }
            // `state` keeps its independent reference until this invocation ends.
            unsafe {
                let _ = RemoveWindowSubclass(window, Some(callback), SUBCLASS_ID);
                drop(Rc::from_raw(reference));
            }
            state.clear(window);
        }
        WM_DELIVER => {
            let delivery = { lock_queue(&state.queue).pending.take() };
            if let Some(delivery) = delivery {
                state.apply(window, delivery);
            }
            return LRESULT(0);
        }
        WM_TIMER
            if state
                .indicator
                .get()
                .is_some_and(|id| word.0 == id as usize) =>
        {
            state.clear(window);
            return LRESULT(0);
        }
        WM_INDICATOR
            if state
                .indicator
                .get()
                .is_some_and(|id| word.0 == id as usize) =>
        {
            match parameter.0 as u32 {
                NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => state.clear(window),
                NIN_BALLOONUSERCLICK => {
                    state.clear(window);
                    if state.open.get() {
                        // This runs only on the user click callback for the active indicator.
                        unsafe {
                            let show = if IsIconic(window).as_bool() {
                                SW_RESTORE
                            } else {
                                SW_SHOW
                            };
                            let _ = ShowWindow(window, show);
                            let _ = SetForegroundWindow(window);
                        }
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        _ => {}
    }
    // All unhandled messages continue down the existing Iced HWND subclass chain.
    unsafe { DefSubclassProc(window, message, word, parameter) }
}

impl Subscriber {
    fn apply(&self, window: HWND, delivery: Delivery) {
        self.clear(window);
        let Some(body) = delivery.body else { return };
        // Reserve a distinct identifier for late timer and shell callbacks.
        let id = 0x4346_0000 | ((delivery.revision as u32) & 0xFFFF);
        let mut data = indicator_data(window, id);
        data.uFlags = NIF_ICON | NIF_MESSAGE;
        data.uCallbackMessage = WM_INDICATOR;
        // The icon belongs to the existing window or to the system. Shell32
        // copies its pixels and this adapter does not acquire a handle to free.
        let icon =
            unsafe { SendMessageW(window, WM_GETICON, Some(WPARAM(ICON_BIG as usize)), None) };
        data.hIcon = HICON(icon.0 as *mut _);
        if data.hIcon.is_invalid() {
            let Ok(system_icon) = (unsafe { LoadIconW(None, IDI_APPLICATION) }) else {
                return;
            };
            data.hIcon = system_icon;
        }
        if !self.open.get() || !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
            return;
        }
        self.indicator.set(Some(id));
        if !self.open.get() {
            self.clear(window);
            return;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION;
        // Version 3 delivers the indicator ID in wParam and event code in lParam.
        let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) };
        data.uFlags = NIF_INFO | NIF_REALTIME;
        data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
        let title = delivery
            .sender
            .as_ref()
            .map_or("Campfire", |sender| sender.name.as_str());
        notification_text(&mut data.szInfoTitle, title);
        notification_text(&mut data.szInfo, &body);
        // Windows sends balloon hide/click callbacks. The timer also handles
        // system suppression, which may produce no callback.
        if self.indicator.get() != Some(id) {
            return;
        }
        if unsafe { SetTimer(Some(window), id as usize, INDICATOR_TIMEOUT_MS, None) } == 0 {
            self.clear(window);
            return;
        }
        let avatar = delivery.sender.and_then(|sender| sender.avatar);
        if let Some(avatar) = avatar
            && let Some(image) = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
                avatar.width,
                avatar.height,
                avatar.rgba.as_ref(),
            )
        {
            if self.show_avatar(id, &mut data, &image) {
                return;
            }
            let width = unsafe { GetSystemMetrics(SM_CXICON) }.clamp(16, 256) as u32;
            let height = unsafe { GetSystemMetrics(SM_CYICON) }.clamp(16, 256) as u32;
            let resized = image::imageops::resize(
                &image,
                width,
                height,
                image::imageops::FilterType::Lanczos3,
            );
            if self.show_avatar(id, &mut data, &resized) {
                return;
            }
        }
        data.hBalloonIcon = data.hIcon;
        if self.indicator.get() == Some(id)
            && !unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool()
        {
            self.clear(window);
        }
    }

    fn show_avatar(
        &self,
        id: u32,
        data: &mut NOTIFYICONDATAW,
        image: &impl image::GenericImageView<Pixel = image::Rgba<u8>>,
    ) -> bool {
        if self.indicator.get() != Some(id) {
            return false;
        }
        let Ok(icon) = avatar_icon(image) else {
            return false;
        };
        data.hBalloonIcon = icon;
        let shown = unsafe { Shell_NotifyIconW(NIM_MODIFY, data) }.as_bool();
        if shown && self.indicator.get() == Some(id) {
            self.balloon.set(Some(icon));
        } else {
            // No live notification references this icon, including after a reentrant dismissal.
            let _ = unsafe { DestroyIcon(icon) };
        }
        shown
    }

    fn clear(&self, window: HWND) {
        if let Some(id) = self.indicator.take() {
            let balloon = self.balloon.take();
            unsafe {
                let _ = KillTimer(Some(window), id as usize);
                let _ = Shell_NotifyIconW(NIM_DELETE, &indicator_data(window, id));
                if let Some(icon) = balloon {
                    let _ = DestroyIcon(icon);
                }
            }
        }
    }
}

fn indicator_data(window: HWND, id: u32) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: id,
        ..Default::default()
    }
}

fn notification_text(target: &mut [u16], body: &str) {
    let mut remaining = target.len() - 1;
    let mut offset = 0;
    for character in body.chars() {
        let width = character.len_utf16();
        if width > remaining {
            break;
        }
        character.encode_utf16(&mut target[offset..offset + width]);
        offset += width;
        remaining -= width;
    }
    target[offset] = 0;
}

fn avatar_icon(
    avatar: &impl image::GenericImageView<Pixel = image::Rgba<u8>>,
) -> windows::core::Result<HICON> {
    let (width, height) = avatar.dimensions();
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    let mask_stride = width.div_ceil(16) as usize * 2;
    let mut mask = vec![0u8; mask_stride * height as usize];
    for (column, row, pixel) in avatar.pixels() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW},
        UI::WindowsAndMessaging::{GetIconInfo, ICONINFO},
    };

    #[test]
    fn native_friend_avatar_keeps_the_cached_dimensions() -> anyhow::Result<()> {
        let side = 96;
        let avatar = image::RgbaImage::from_pixel(side, side, image::Rgba([245, 128, 32, 255]));
        let icon = avatar_icon(&avatar)?;
        let mut info = ICONINFO::default();
        // GetIconInfo gives the caller independent copies of the icon bitmaps.
        unsafe {
            let result = GetIconInfo(icon, &mut info);
            let _ = DestroyIcon(icon);
            result?;
        }

        let mut bitmap = BITMAP::default();
        let bitmap_size = std::mem::size_of::<BITMAP>() as i32;
        let read = unsafe {
            let read = GetObjectW(
                info.hbmColor.into(),
                bitmap_size,
                Some((&mut bitmap as *mut BITMAP).cast()),
            );
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
            read
        };
        assert_eq!(read, bitmap_size);
        assert_eq!(
            (bitmap.bmWidth, bitmap.bmHeight),
            (side as i32, side as i32)
        );
        Ok(())
    }
}
