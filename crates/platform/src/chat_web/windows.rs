use anyhow::{Result, bail, ensure};
use campfire_application::chat::web::{PlayerLayout, WebLink};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use std::num::NonZeroIsize;
use windows::{
    Win32::{
        Foundation::HWND,
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE},
            Shell::ShellExecuteW,
            WindowsAndMessaging::{GetForegroundWindow, IsWindow, SW_SHOWNORMAL},
        },
    },
    core::{PCWSTR, w},
};

pub(super) fn open_link(link: WebLink) -> Result<()> {
    let url: Vec<u16> = link.as_str().encode_utf16().chain(Some(0)).collect();
    // The validated URL is passed as the file argument, never to a command interpreter.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(url.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    ensure!(result.0 as isize > 32, "browser launch failed");
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct Parent(NonZeroIsize);
impl Parent {
    pub(super) fn bind(owner: WindowHandle<'_>) -> Result<(Self, PlayerLayout)> {
        let RawWindowHandle::Win32(handle) = owner.as_raw() else {
            bail!("Expected a Win32 window");
        };
        Ok((Self(handle.hwnd), PlayerLayout::Embedded))
    }
}
#[derive(Clone, Copy)]
pub(super) struct Host(Parent);
impl HasWindowHandle for Host {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // Iced owns this window. The UI closes the player before allowing its parent to close.
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0.0)))
        })
    }
}
impl Host {
    pub(super) fn new(parent: Parent) -> Result<Self> {
        ensure!(
            unsafe { IsWindow(Some(HWND(parent.0.get() as _))) }.as_bool(),
            "Parent closed"
        );
        Ok(Self(parent))
    }
    pub(super) fn show(&self, builder: wry::WebViewBuilder<'_>, url: &str) -> Result<wry::WebView> {
        Ok(builder.with_url(url).build_as_child(self)?)
    }
    pub(super) fn poll(&self) -> Result<bool> {
        let owner = HWND(self.0.0.get() as _);
        Ok(unsafe { GetForegroundWindow() } != owner
            || unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) } >= 0)
    }
}
