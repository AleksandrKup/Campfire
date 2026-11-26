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
