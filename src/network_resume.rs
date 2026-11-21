//! Native resume notifications with opaque tokens; callbacks never borrow app memory.
#[cfg(windows)]
use anyhow::Context;
use anyhow::Result;
use eframe::egui;
#[cfg(windows)]
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    },
};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{ERROR_SUCCESS, HANDLE},
    System::Power::{
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, PowerRegisterSuspendResumeNotification,
        PowerUnregisterSuspendResumeNotification,
    },
    UI::WindowsAndMessaging::{
        DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    },
};
const ROOM: u8 = 1;
const CONTACTS: u8 = 2;
#[cfg(windows)]
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);
#[cfg(windows)]
static LISTENERS: OnceLock<Mutex<HashMap<usize, Weak<ResumeState>>>> = OnceLock::new();
#[cfg(windows)]
struct ResumeState {
    pending: AtomicU8,
    repaint: egui::Context,
}
#[derive(Default)]
struct Pending {
    room: bool,
    contacts: bool,
}
#[cfg(windows)]
pub(crate) struct Monitor {
    token: usize,
    state: Arc<ResumeState>,
    registration: HPOWERNOTIFY,
    _parameters: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
}
#[cfg(windows)]
unsafe extern "system" fn resumed(
    context: *const c_void,
    notification: u32,
    _: *const c_void,
) -> u32 {
    if notification != PBT_APMRESUMEAUTOMATIC && notification != PBT_APMRESUMESUSPEND {
        return 0;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let state = LISTENERS.get().and_then(|listeners| {
            listeners
                .lock()
                .ok()
                .and_then(|listeners| listeners.get(&(context as usize)).and_then(Weak::upgrade))
        });
        if let Some(state) = state {
            state.pending.fetch_or(ROOM | CONTACTS, Ordering::Release);
            state.repaint.request_repaint();
        }
    }));
    0
}
#[cfg(windows)]
impl Monitor {
    pub(crate) fn new(repaint: egui::Context) -> Result<Self> {
        let mut token = NEXT_TOKEN.load(Ordering::Relaxed);
        loop {
            let next = token
                .checked_add(1)
                .context("Закончились идентификаторы уведомлений питания")?;
            match NEXT_TOKEN.compare_exchange_weak(
                token,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(current) => token = current,
            }
        }
        let state = Arc::new(ResumeState {
            pending: AtomicU8::new(0),
            repaint,
        });
        let listeners = LISTENERS.get_or_init(|| Mutex::new(HashMap::new()));
        listeners
            .lock()
            .map_err(|_| anyhow::anyhow!("Служба уведомлений питания недоступна"))?
            .insert(token, Arc::downgrade(&state));
        let parameters = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(resumed),
            Context: token as *mut c_void,
        });
        let mut registration = std::ptr::null_mut();
        let status = unsafe {
            PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_CALLBACK,
                HANDLE(
                    (&*parameters as *const DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS)
                        .cast_mut()
                        .cast(),
                ),
                &mut registration,
            )
        };
        if status != ERROR_SUCCESS {
            if let Ok(mut listeners) = listeners.lock() {
                listeners.remove(&token);
            }
            return Err(std::io::Error::from_raw_os_error(status.0 as i32))
                .context("Подписка на возобновление Windows");
        }
        Ok(Self {
            token,
            state,
            registration: HPOWERNOTIFY(registration as isize),
            _parameters: parameters,
        })
    }
    fn take_pending(&self) -> Pending {
        let bits = self.state.pending.swap(0, Ordering::AcqRel);
        Pending {
            room: bits & ROOM != 0,
            contacts: bits & CONTACTS != 0,
        }
    }
    fn retry(&self, bits: u8) {
        self.state.pending.fetch_or(bits, Ordering::Release);
        self.state
            .repaint
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
    #[cfg(test)]
    pub(crate) fn simulate_resume(&self) {
        unsafe {
            resumed(
                self.token as *const c_void,
                PBT_APMRESUMEAUTOMATIC,
                std::ptr::null(),
            )
        };
    }
}
#[cfg(windows)]
impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(listeners) = LISTENERS.get()
            && let Ok(mut listeners) = listeners.lock()
        {
            listeners.remove(&self.token);
        }
        let status = unsafe { PowerUnregisterSuspendResumeNotification(self.registration) };
        if status != ERROR_SUCCESS {
            eprintln!("Освобождение уведомлений питания: {}", status.0);
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct Monitor {
    repaint: egui::Context,
    suspend_time: std::cell::Cell<i64>,
    pending: std::cell::Cell<u8>,
}

#[cfg(target_os = "linux")]
impl Monitor {
    pub(crate) fn new(repaint: egui::Context) -> Result<Self> {
        Ok(Self {
            repaint,
            suspend_time: std::cell::Cell::new(Self::suspend_time()),
            pending: std::cell::Cell::new(0),
        })
    }

    fn suspend_time() -> i64 {
        use rustix::time::{ClockId, clock_gettime};
        let awake = clock_gettime(ClockId::Monotonic);
        let elapsed = clock_gettime(ClockId::Boottime);
        (elapsed.tv_sec - awake.tv_sec) * 1_000_000_000 + elapsed.tv_nsec - awake.tv_nsec
    }

    fn take_pending(&self) -> Pending {
        let now = Self::suspend_time();
        let suspended = now.saturating_sub(self.suspend_time.get()) >= 100_000_000;
        if suspended {
            self.suspend_time.set(now);
        }
        let bits = self.pending.replace(0) | if suspended { ROOM | CONTACTS } else { 0 };
        Pending {
            room: bits & ROOM != 0,
            contacts: bits & CONTACTS != 0,
        }
    }

    fn retry(&self, flags: u8) {
        self.pending.set(self.pending.get() | flags);
        self.repaint
            .request_repaint_after(std::time::Duration::from_millis(100));
    }

    #[cfg(test)]
    pub(crate) fn simulate_resume(&self) {
        self.pending.set(ROOM | CONTACTS);
    }
}
pub(crate) fn forward_pending(
    monitor: &Monitor,
    contacts: &tokio::sync::mpsc::Sender<crate::networking::contacts::Command>,
    room: Option<&tokio::sync::mpsc::Sender<crate::networking::room::Command>>,
) {
    use tokio::sync::mpsc::error::TrySendError;
    let pending = monitor.take_pending();
    if pending.contacts
        && matches!(
            contacts.try_send(crate::networking::contacts::Command::NetworkChanged),
            Err(TrySendError::Full(_))
        )
    {
        monitor.retry(CONTACTS);
    }
    if pending.room
        && let Some(room) = room
        && matches!(
            room.try_send(crate::networking::room::Command::NetworkChanged),
            Err(TrySendError::Full(_))
        )
    {
        monitor.retry(ROOM);
    }
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn resume_coalesces_notifications_and_retries_only_the_full_service_queue() -> Result<()> {
        use crate::networking::{
            contacts::Command as ContactCommand, room::Command as RoomCommand,
        };
        let monitor = Monitor::new(egui::Context::default())?;
        let (contacts, mut contact_events) = tokio::sync::mpsc::channel(1);
        let (room, mut room_events) = tokio::sync::mpsc::channel(1);
        assert!(
            contacts
                .try_send(ContactCommand::Friends(Vec::new()))
                .is_ok()
        );
        unsafe {
            resumed(
                monitor.token as *const c_void,
                windows::Win32::UI::WindowsAndMessaging::PBT_APMSUSPEND,
                std::ptr::null(),
            )
        };
        let pending = monitor.take_pending();
        assert!(!pending.room && !pending.contacts);
        monitor.simulate_resume();
        monitor.simulate_resume();
        forward_pending(&monitor, &contacts, Some(&room));
        assert!(matches!(
            room_events.try_recv(),
            Ok(RoomCommand::NetworkChanged)
        ));
        assert!(matches!(
            contact_events.try_recv(),
            Ok(ContactCommand::Friends(_))
        ));
        forward_pending(&monitor, &contacts, Some(&room));
        assert!(matches!(
            contact_events.try_recv(),
            Ok(ContactCommand::NetworkChanged)
        ));
        assert!(room_events.try_recv().is_err());
        forward_pending(&monitor, &contacts, Some(&room));
        assert!(contact_events.try_recv().is_err() && room_events.try_recv().is_err());
        let token = monitor.token;
        let state = Arc::downgrade(&monitor.state);
        drop(monitor);
        assert!(state.upgrade().is_none());
        unsafe {
            resumed(
                token as *const c_void,
                PBT_APMRESUMEAUTOMATIC,
                std::ptr::null(),
            )
        };
        Ok(())
    }
}

#[cfg(windows)]
#[test]
#[ignore = "Isolated repeated native power-notification registration; no actual suspend"]
fn repeated_resume_subscriptions_release_native_handles() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    use std::time::Duration;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let count = || -> Result<u32> {
        let mut handles = 0;
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) }?;
        Ok(handles)
    };
    for _ in 0..8 {
        drop(Monitor::new(egui::Context::default())?);
    }
    std::thread::sleep(Duration::from_millis(100));
    let before = count()?;
    for _ in 0..64 {
        drop(Monitor::new(egui::Context::default())?);
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut after = count()?;
    while after > before.saturating_add(2) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        after = count()?;
    }
    println!("Power notification handles before={before}, after={after}");
    anyhow::ensure!(
        after <= before.saturating_add(2),
        "Уведомления питания удерживают дескрипторы"
    );
    Ok(())
}
