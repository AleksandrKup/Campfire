use super::window_activation_message;
use campfire_application::activation::{ActivationRequests, NextActivation};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use tokio::sync::Notify;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::WM_NCDESTROY,
    },
};

const SUBCLASS_ID: usize = 0x43414D41;

#[derive(Clone, Default)]
pub(crate) struct NativeActivation(Arc<Notify>);

impl ActivationRequests for NativeActivation {
    fn next_request(&self) -> NextActivation<'_> {
        Box::pin(async {
            self.0.notified().await;
            Some(())
        })
    }
}

struct CallbackState {
    message: u32,
    signal: Arc<Notify>,
}

impl NativeActivation {
    pub(crate) fn attach(&self, window: &(impl HasWindowHandle + ?Sized)) -> anyhow::Result<()> {
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            anyhow::bail!("Не найдено окно Windows");
        };
        let window = HWND(handle.hwnd.get() as *mut _);
        if unsafe { GetWindowSubclass(window, Some(callback), SUBCLASS_ID, None) }.as_bool() {
            return Ok(());
        }
        let message = window_activation_message();
        anyhow::ensure!(
            message != 0,
            "Не удалось зарегистрировать сообщение активации"
        );
        let state = Box::into_raw(Box::new(CallbackState {
            message,
            signal: self.0.clone(),
        }));
        // Iced's window::run executes this on the thread that owns the HWND.
        if !unsafe { SetWindowSubclass(window, Some(callback), SUBCLASS_ID, state as usize) }
            .as_bool()
        {
            drop(unsafe { Box::from_raw(state) });
            anyhow::bail!("Не удалось подключить активацию окна");
        }
        Ok(())
    }
}

unsafe extern "system" fn callback(
    window: HWND,
    message: u32,
    word: WPARAM,
    parameter: LPARAM,
    _subclass: usize,
    reference: usize,
) -> LRESULT {
    let state = reference as *mut CallbackState;
    if message == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(window, Some(callback), SUBCLASS_ID);
            drop(Box::from_raw(state));
        }
    } else {
        let state = unsafe { &*state };
        if message == state.message {
            state.signal.notify_one();
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(window, message, word, parameter) }
}
