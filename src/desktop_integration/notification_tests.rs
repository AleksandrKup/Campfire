use super::*;
use raw_window_handle::{HandleError, Win32WindowHandle, WindowHandle};
use std::num::NonZeroIsize;
use windows::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW};

struct TestWindow(HWND);
impl HasWindowHandle for TestWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = Win32WindowHandle::new(NonZeroIsize::new(self.0.0 as isize).unwrap());
        // The TestWindow owns the HWND until this borrow and its integration end.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}
impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

fn icon_dimensions(icon: HICON) -> anyhow::Result<(i32, i32)> {
    let mut info = ICONINFO::default();
    let mut bitmap = BITMAP::default();
    // GetIconInfo gives the caller its own copies of the color and mask bitmaps.
    let read = unsafe {
        GetIconInfo(icon, &mut info)?;
        let read = GetObjectW(
            info.hbmColor.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bitmap as *mut BITMAP).cast()),
        );
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        read
    };
    anyhow::ensure!(read == std::mem::size_of::<BITMAP>() as i32);
    Ok((bitmap.bmWidth, bitmap.bmHeight))
}

#[test]
fn native_friend_avatar_keeps_the_cached_dimensions() -> anyhow::Result<()> {
    let side = crate::profile_avatar::SIDE;
    let avatar = image::RgbaImage::from_pixel(side, side, image::Rgba([245, 128, 32, 255]));
    let icon = avatar_icon(&avatar)?;
    let dimensions = icon_dimensions(icon);
    release_balloon_icon(icon);
    assert_eq!(dimensions?, (side as i32, side as i32));
    Ok(())
}

#[test]
#[ignore = "Explicit synthetic Windows tray notification; no personal content or screen capture"]
fn native_notification_and_callback_use_an_isolated_message_window() -> anyhow::Result<()> {
    let window = TestWindow(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("Campfire notification fixture"),
            WINDOW_STYLE::default(),
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )?
    });
    let desktop = DesktopIntegration::new(&window, &eframe::egui::Context::default())?;
    anyhow::ensure!(
        !desktop.is_focused(),
        "Hidden fixture must not take foreground focus"
    );
    let side = crate::profile_avatar::SIDE;
    let avatar = image::RgbaImage::from_pixel(side, side, image::Rgba([245, 128, 32, 255]));
    anyhow::ensure!(
        desktop.notify_with_avatar("Тестовый друг", "Теперь в сети", Some(&avatar)),
        "Shell rejected the avatar notification"
    );
    assert_eq!(
        icon_dimensions(desktop.balloon_icon.get())?,
        (side as i32, side as i32)
    );
    println!("Windows accepted a notification with the original {side}×{side} avatar");
    desktop.dismiss_notification();
    anyhow::ensure!(
        desktop.notify_with_avatar("Campfire", "Новое сообщение в Campfire", None),
        "Shell rejected the Campfire icon notification"
    );
    // Inject this fixture's callback directly; no system mouse/keyboard input.
    unsafe {
        SendMessageW(
            window.0,
            TRAY_MESSAGE,
            Some(WPARAM(1)),
            Some(LPARAM(NIN_BALLOONUSERCLICK as isize)),
        );
    }
    anyhow::ensure!(
        matches!(desktop.actions().as_slice(), [DesktopAction::Show]),
        "Notification callback did not request opening the window"
    );
    desktop.dismiss_notification();
    drop(desktop);
    println!(
        "Windows accepted the synthetic tray notification; isolated callback requested Show; tray icon removed"
    );
    Ok(())
}
