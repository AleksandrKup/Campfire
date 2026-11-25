//! Native desktop notifications behind the Application publisher port.

use campfire_application::notifications::{Delivery, Publisher};
use std::{future::Future, pin::Pin, sync::Arc};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::Native;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Native;

/// Delivers desktop alerts for the current session when enabled by composition.
pub struct DesktopNotifications {
    native: Option<Native>,
}

impl DesktopNotifications {
    /// A disabled publisher does not attach window state or contact the desktop shell.
    pub fn new(enabled: bool) -> Self {
        Self {
            native: enabled.then(Native::default),
        }
    }

    #[cfg(windows)]
    /// Attach on the thread that owns the native main window.
    pub fn attach(
        &self,
        window: &(impl raw_window_handle::HasWindowHandle + ?Sized),
    ) -> anyhow::Result<()> {
        if let Some(native) = &self.native {
            native.attach(window)?;
        }
        Ok(())
    }
}

impl Publisher for DesktopNotifications {
    fn deliver(self: Arc<Self>, delivery: Delivery) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async move {
            if let Some(native) = &self.native {
                native.submit(delivery).await;
            }
        })
    }
}
