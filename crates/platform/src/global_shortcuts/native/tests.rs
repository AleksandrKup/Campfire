use super::*;
const OVERLAY_SLOT: usize = Action::Overlay as usize;
use windows::{
    Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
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
#[ignore = "Explicit temporary native hotkey registration; synthetic callbacks, no key injection"]
fn native_registration_rejects_conflicts_routes_current_bindings_and_releases_on_drop() {
    let window = TestWindow(
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Campfire synthetic hotkeys"),
                WINDOW_STYLE(0),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .unwrap(),
    );
    let second = TestWindow(
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Campfire synthetic contender"),
                WINDOW_STYLE(0),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .unwrap(),
    );
    let wakeup: Wakeup = std::sync::Arc::new(|| {});
    let mut owner = Registration::for_window(window.0, wakeup.clone()).unwrap();
    let mut preferences = Preferences::default();
    preferences.overlay.enabled = true;
    preferences.overlay.binding.control = true;
    preferences.overlay.binding.alt = true;
    preferences.overlay.binding.shift = true;
    // Use an available F13–F24 chord; never displace another application's binding.
    let binding = (0x7c..=0x87)
        .find_map(|virtual_key| {
            preferences.overlay.binding.virtual_key = virtual_key;
            owner.configure(&preferences, None);
            owner.state.active.get()[OVERLAY_SLOT]
        })
        .expect("No synthetic hotkey chord available");
    assert!(owner.errors.is_empty());
    let reference = (&*owner.state as *const State) as usize;
    let parameter =
        LPARAM(((u32::from(binding.virtual_key) << 16) | modifiers(binding).0) as isize);
    unsafe {
        callback(
            window.0,
            WM_HOTKEY,
            WPARAM(FIRST_ID as usize + OVERLAY_SLOT),
            parameter,
            SUBCLASS_ID,
            reference,
        );
    }
    assert!(matches!(owner.actions().as_slice(), [Action::Overlay]));
    let mut contender = Registration::for_window(second.0, wakeup).unwrap();
    contender.configure(&preferences, None);
    assert_eq!(contender.errors.len(), 1);
    assert!(contender.state.active.get()[OVERLAY_SLOT].is_none());
    // A stale callback with another virtual key is not delivered.
    unsafe {
        callback(
            window.0,
            WM_HOTKEY,
            WPARAM(FIRST_ID as usize + OVERLAY_SLOT),
            LPARAM(0),
            SUBCLASS_ID,
            reference,
        );
    }
    assert!(owner.actions().is_empty());
    drop(owner);
    contender.retry();
    contender.configure(&preferences, None);
    assert!(contender.errors.is_empty());
    assert_eq!(contender.state.active.get()[OVERLAY_SLOT], Some(binding));
    contender.configure(&Preferences::default(), None);
    assert_eq!(contender.state.active.get(), [None; ACTION_COUNT]);
}

#[test]
#[ignore = "Requires a Windows desktop session and uses only its own windows and synthetic messages"]
fn hidden_main_window_receives_voice_and_overlay_shortcuts_without_becoming_visible() {
    use campfire_application::desktop::OverlayPlatform;
    use raw_window_handle::{RawWindowHandle, Win32WindowHandle};
    use std::num::NonZeroIsize;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsWindowVisible, SW_HIDE, SW_SHOWNOACTIVATE, SendMessageW, ShowWindow, WS_POPUP,
    };

    let popup = |title| {
        TestWindow(
            unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    title,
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
        )
    };
    let main = popup(w!("Campfire tray shortcut fixture"));
    let overlay = popup(w!("Campfire tray overlay fixture"));
    let overlay_handle = RawWindowHandle::Win32(Win32WindowHandle::new(
        NonZeroIsize::new(overlay.0.0 as isize).unwrap(),
    ));
    let overlay_platform = crate::game_overlay::DesktopOverlay::default();
    overlay_platform.prepare(overlay_handle, 32.0).unwrap();
    unsafe {
        let _ = ShowWindow(main.0, SW_SHOWNOACTIVATE);
        assert!(IsWindowVisible(main.0).as_bool());
        let _ = ShowWindow(main.0, SW_HIDE);
    }

    let mut registration = Registration::for_window(main.0, std::sync::Arc::new(|| {})).unwrap();
    let mut overlay_visible = false;
    for action in [
        Action::Mute,
        Action::Deafen,
        Action::Overlay,
        Action::Overlay,
    ] {
        let index = action as usize;
        let mut preferences = Preferences::default();
        let selected = (0x7c..=0x87)
            .find_map(|virtual_key| {
                let mut entry = preferences.entry(action);
                entry.enabled = true;
                entry.binding = Binding {
                    virtual_key,
                    control: true,
                    alt: true,
                    shift: true,
                };
                preferences.set_entry(action, entry);
                registration.configure(&preferences, None);
                registration.state.active.get()[index]
            })
            .expect("No synthetic hotkey chord available");

        let key = ((u32::from(selected.virtual_key) << 16) | modifiers(selected).0) as isize;
        unsafe {
            SendMessageW(
                main.0,
                WM_HOTKEY,
                Some(WPARAM(FIRST_ID as usize + index)),
                Some(LPARAM(key)),
            );
        }
        assert_eq!(registration.actions(), [action]);
        if action == Action::Overlay {
            overlay_visible = !overlay_visible;
            overlay_platform.set_visibility(overlay_handle, overlay_visible);
        }
        unsafe {
            assert!(!IsWindowVisible(main.0).as_bool());
            assert_eq!(IsWindowVisible(overlay.0).as_bool(), overlay_visible);
        }
    }
}
