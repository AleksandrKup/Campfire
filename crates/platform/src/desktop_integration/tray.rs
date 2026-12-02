use campfire_application::desktop::{
    DesktopPalette, StartupChange, TrayEvent, TrayEvents, TrayLabels, TrayPlatform,
};
use raw_window_handle::RawWindowHandle;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{Mutex, mpsc, watch};

#[cfg(target_os = "linux")]
#[path = "tray/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "tray/windows.rs"]
mod platform;

pub struct DesktopTray {
    shared: Arc<State>,
    events: Mutex<mpsc::Receiver<TrayEvent>>,
    #[cfg(target_os = "linux")]
    _worker: Option<platform::Worker>,
}

struct State {
    events: mpsc::Sender<TrayEvent>,
    startup: AtomicBool,
    labels: watch::Sender<TrayLabels>,
    #[cfg(windows)]
    palette: watch::Sender<Option<DesktopPalette>>,
}

impl State {
    fn send(&self, event: TrayEvent) {
        let _ = self.events.try_send(event);
    }

    fn startup(&self) -> bool {
        self.startup.load(Ordering::Relaxed)
    }

    fn labels(&self) -> TrayLabels {
        *self.labels.borrow()
    }
}

impl DesktopTray {
    pub fn new(labels: TrayLabels) -> Self {
        let (sender, events) = mpsc::channel(32);
        let shared = Arc::new(State {
            events: sender,
            startup: AtomicBool::new(crate::desktop_integration::startup_enabled()),
            labels: watch::Sender::new(labels),
            #[cfg(windows)]
            palette: watch::Sender::new(None),
        });
        Self {
            #[cfg(target_os = "linux")]
            _worker: platform::Worker::start(shared.clone())
                .map_err(|error| {
                    eprintln!("system tray: {error:#}");
                })
                .ok(),
            shared,
            events: Mutex::new(events),
        }
    }
}

impl TrayPlatform for DesktopTray {
    fn startup_enabled(&self) -> bool {
        self.shared.startup.load(Ordering::Relaxed)
    }
    fn apply_palette(&self, window: RawWindowHandle, palette: DesktopPalette) {
        #[cfg(windows)]
        {
            self.shared.palette.send_replace(Some(palette));
            platform::apply_caption(window, palette);
        }
        #[cfg(target_os = "linux")]
        let _ = (window, palette);
    }

    fn attach(&self, window: RawWindowHandle) -> bool {
        #[cfg(windows)]
        {
            platform::attach(window, self.shared.clone())
                .map_err(|error| {
                    eprintln!("system tray: {error:#}");
                })
                .is_ok()
        }
        #[cfg(target_os = "linux")]
        {
            matches!(window, RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
        }
    }

    fn next_event(&self) -> TrayEvents<'_> {
        Box::pin(async { self.events.lock().await.recv().await })
    }

    fn set_labels(&self, labels: TrayLabels) {
        self.shared.labels.send_replace(labels);
    }

    fn toggle_startup(&self) -> StartupChange<'_> {
        let shared = self.shared.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                use crate::desktop_integration::{set_startup, startup_enabled};
                let result = set_startup(!startup_enabled());
                shared.startup.store(startup_enabled(), Ordering::Relaxed);
                result.map_err(|error| eprintln!("startup: {error:#}"))
            })
            .await
            .map_err(|error| eprintln!("startup worker: {error}"))?
        })
    }
}
