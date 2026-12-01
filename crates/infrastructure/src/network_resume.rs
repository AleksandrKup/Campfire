//! Native resume notifications with opaque tokens; callbacks never borrow app memory.
#[cfg(windows)]
use anyhow::Context;
use anyhow::Result;
use std::time::Duration;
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
const RETRY_DELAY: Duration = Duration::from_millis(100);

/// Actor whose bounded command queue could not accept its resume notification.
pub enum Service {
    Room,
    Contacts,
}

impl Service {
    fn flag(self) -> u8 {
        match self {
            Self::Room => ROOM,
            Self::Contacts => CONTACTS,
        }
    }
}

type Wake = Box<dyn Fn(Duration) + Send + Sync>;
#[cfg(windows)]
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);
#[cfg(windows)]
static LISTENERS: OnceLock<Mutex<HashMap<usize, Weak<ResumeState>>>> = OnceLock::new();
#[cfg(windows)]
struct ResumeState {
    pending: AtomicU8,
    wake: Wake,
}
#[derive(Default)]
pub struct Pending {
    pub room: bool,
    pub contacts: bool,
}
#[cfg(windows)]
pub struct Monitor {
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
            (state.wake)(Duration::ZERO);
        }
    }));
    0
}
#[cfg(windows)]
impl Monitor {
    /// Requests another poll after the indicated delay. Windows can call this from its power callback.
    pub fn new(wake: impl Fn(Duration) + Send + Sync + 'static) -> Result<Self> {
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
            wake: Box::new(wake),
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
    pub fn take_pending(&self) -> Pending {
        let bits = self.state.pending.swap(0, Ordering::AcqRel);
        Pending {
            room: bits & ROOM != 0,
            contacts: bits & CONTACTS != 0,
        }
    }
    pub fn retry(&self, service: Service) {
        self.state
            .pending
            .fetch_or(service.flag(), Ordering::Release);
        (self.state.wake)(RETRY_DELAY);
    }
    #[cfg(feature = "test-support")]
    pub fn simulate_resume(&self) {
        unsafe {
            resumed(
                self.token as *const c_void,
                PBT_APMRESUMEAUTOMATIC,
                std::ptr::null(),
            )
        };
    }

    #[cfg(feature = "test-support")]
    pub fn simulate_suspend(&self) {
        unsafe {
            resumed(
                self.token as *const c_void,
                windows::Win32::UI::WindowsAndMessaging::PBT_APMSUSPEND,
                std::ptr::null(),
            )
        };
    }

    #[cfg(feature = "test-support")]
    pub fn verify_release_after_drop(self) {
        let token = self.token;
        let state = Arc::downgrade(&self.state);
        drop(self);
        assert!(state.upgrade().is_none());
        unsafe {
            resumed(
                token as *const c_void,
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
pub struct Monitor {
    wake: Wake,
    suspend_time: std::cell::Cell<i64>,
    pending: std::cell::Cell<u8>,
}

#[cfg(target_os = "linux")]
impl Monitor {
    /// Requests another poll after the indicated delay when an actor queue is full.
    pub fn new(wake: impl Fn(Duration) + Send + Sync + 'static) -> Result<Self> {
        Ok(Self {
            wake: Box::new(wake),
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

    pub fn take_pending(&self) -> Pending {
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

    pub fn retry(&self, service: Service) {
        self.pending.set(self.pending.get() | service.flag());
        (self.wake)(RETRY_DELAY);
    }

    #[cfg(feature = "test-support")]
    pub fn simulate_resume(&self) {
        self.pending.set(ROOM | CONTACTS);
    }
}
