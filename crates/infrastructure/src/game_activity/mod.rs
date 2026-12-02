use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub enabled: bool,
    pub steam_auto: bool,
    pub executable: Option<PathBuf>,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq)]
enum Selection {
    Manual {
        executable: PathBuf,
        name: String,
    },
    #[cfg(windows)]
    Steam,
}
impl Preferences {
    fn selection(&self) -> Result<Option<Selection>> {
        #[cfg(windows)]
        use std::os::windows::ffi::OsStrExt;
        if !self.enabled {
            return Ok(None);
        }
        if self.steam_auto {
            #[cfg(windows)]
            return Ok(Some(Selection::Steam));
            #[cfg(not(windows))]
            return Ok(None);
        }
        let executable = self
            .executable
            .as_ref()
            .context("Выбери исполняемый файл игры")?;
        ensure!(
            executable.is_absolute() && executable.as_os_str().to_str().is_some(),
            "Нужен полный путь к игре"
        );
        #[cfg(windows)]
        ensure!(
            executable.as_os_str().encode_wide().count() <= 32760
                && executable
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("exe")),
            "Нужен полный путь к EXE игры"
        );
        let name = normalize_name(&self.name);
        ensure!(!name.is_empty(), "Впиши имя игры для показа друзьям");
        Ok(Some(Selection::Manual {
            executable: executable.clone(),
            name,
        }))
    }
}

use campfire_application::profile::status::normalize_activity as normalize_name;

#[cfg(windows)]
mod process;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod process;
#[cfg(windows)]
mod steam;

struct Probe {
    selection: Selection,
    cancelled: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<Option<String>, String>>,
}
impl Probe {
    fn start(selection: Selection) -> Result<Self> {
        Self::start_with(selection, |selection, stopping| match selection {
            Selection::Manual { executable, name } => process::is_running(&executable, &stopping)
                .map(|running| running.then_some(name))
                .map_err(|error| format!("Проверка игры: {error:#}")),
            #[cfg(windows)]
            Selection::Steam => Ok(steam::current_game(&stopping)),
        })
    }

    fn start_with(
        selection: Selection,
        inspect: impl FnOnce(Selection, Arc<AtomicBool>) -> Result<Option<String>, String>
        + Send
        + 'static,
    ) -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopping = cancelled.clone();
        let requested = selection.clone();
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("campfire-game-probe".into())
            .spawn(move || {
                let result = inspect(requested, stopping);
                let _ = sender.send(result);
            })?;
        // The worker owns its path, cancellation flag and sender, never UI state.
        // Detach: a blocked filesystem call must not hold up closing Campfire.
        drop(worker);
        Ok(Self {
            selection,
            cancelled,
            receiver,
        })
    }
    fn poll(&self) -> Option<Result<Option<String>, String>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Проверка игры прервана".into())),
        }
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Activity {
    selection: Option<Selection>,
    detected_name: Option<String>,
    probe: Option<Probe>,
    next_probe: Option<Instant>,
    last_public_name: Option<String>,
    last_public_error: Option<String>,
    pub error: Option<String>,
}
impl Activity {
    pub fn public_name(&self, preferences: &Preferences, visible: bool) -> Option<String> {
        if !visible || self.detected_name.is_none() {
            return None;
        }
        let current = preferences.selection().ok().flatten()?;
        if self.selection.as_ref() == Some(&current) {
            self.detected_name.clone()
        } else {
            None
        }
    }
    fn accept_result(&mut self, selection: &Selection, result: Result<Option<String>, String>) {
        if self.selection.as_ref() != Some(selection) {
            return;
        }
        match result {
            Ok(name) => {
                self.detected_name = name;
                self.error = None;
            }
            Err(error) => {
                self.detected_name = None;
                self.error = Some(error);
            }
        }
    }
    pub fn poll(&mut self, preferences: &Preferences, visible: bool) -> bool {
        let now = Instant::now();
        let selected = if visible {
            preferences.selection()
        } else {
            Ok(None)
        };
        let selection = match selected {
            Ok(selection) => {
                if selection.is_none() {
                    self.error = None;
                }
                selection
            }
            Err(error) => {
                self.error = Some(error.to_string());
                None
            }
        };
        if self.selection != selection {
            self.selection = selection;
            self.detected_name = None;
            if self.selection.is_some() {
                self.error = None;
            }
            self.next_probe = Some(now + Duration::from_millis(250));
            if let Some(probe) = &self.probe {
                probe.cancelled.store(true, Ordering::Relaxed);
            }
        }
        if let Some(result) = self.probe.as_ref().and_then(Probe::poll) {
            let probe = self.probe.take().expect("A probe returned the result");
            if !probe.cancelled.load(Ordering::Relaxed) {
                self.accept_result(&probe.selection, result);
                self.next_probe = Some(now + Duration::from_secs(2));
            }
        }
        if self.selection.is_some()
            && self.probe.is_none()
            && self.next_probe.is_none_or(|next| now >= next)
        {
            match Probe::start(self.selection.clone().expect("Selection was checked")) {
                Ok(probe) => self.probe = Some(probe),
                Err(error) => {
                    self.detected_name = None;
                    self.error = Some(format!("Не удалось проверить игру: {error:#}"));
                    self.next_probe = Some(now + Duration::from_secs(2));
                }
            }
        }
        let published = self.public_name(preferences, visible);
        let changed = published != self.last_public_name || self.error != self.last_public_error;
        self.last_public_name = published;
        self.last_public_error.clone_from(&self.error);
        changed
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
#[path = "tests.rs"]
pub mod test_support;

#[cfg(all(windows, feature = "test-support"))]
#[doc(hidden)]
pub use steam::reports_only_a_confirmed_game_from_the_same_live_steam_session;
