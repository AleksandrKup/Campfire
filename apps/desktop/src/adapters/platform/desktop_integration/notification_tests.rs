use super::*;
use raw_window_handle::{HandleError, Win32WindowHandle, WindowHandle};
use std::num::NonZeroIsize;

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
            Some(HWND_MESSAGE),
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
    anyhow::ensure!(
        desktop.notify("Синтетическая проверка уведомления Campfire"),
        "Shell rejected the notification request"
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
