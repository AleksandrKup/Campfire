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
pub(crate) struct Preferences {
    pub enabled: bool,
    pub executable: Option<PathBuf>,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq)]
struct Selection {
    executable: PathBuf,
    name: String,
}
impl Preferences {
    fn selection(&self) -> Result<Option<Selection>> {
        #[cfg(windows)]
        use std::os::windows::ffi::OsStrExt;
        if !self.enabled {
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
        Ok(Some(Selection {
            executable: executable.clone(),
            name,
        }))
    }
}

pub(crate) fn normalize_name(name: &str) -> String {
    name.chars()
        .filter(|character| !character.is_control())
        .take(64)
        .collect::<String>()
        .trim()
        .into()
}

#[cfg(windows)]
mod process;
#[cfg(target_os = "linux")]
#[path = "game_activity/linux.rs"]
mod process;

struct Probe {
    selection: Selection,
    cancelled: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<bool, String>>,
}
impl Probe {
    fn start(selection: Selection) -> Result<Self> {
        Self::start_with(selection, |executable, stopping| {
            process::is_running(&executable, &stopping)
                .map_err(|error| format!("Проверка игры: {error:#}"))
        })
    }

    fn start_with(
        selection: Selection,
        inspect: impl FnOnce(PathBuf, Arc<AtomicBool>) -> Result<bool, String> + Send + 'static,
    ) -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopping = cancelled.clone();
        let executable = selection.executable.clone();
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("campfire-game-probe".into())
            .spawn(move || {
                let result = inspect(executable, stopping);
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
    fn poll(&self) -> Option<Result<bool, String>> {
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
pub(crate) struct Activity {
    selection: Option<Selection>,
    running: bool,
    probe: Option<Probe>,
    next_probe: Option<Instant>,
    last_public_name: Option<String>,
    pub error: Option<String>,
}
impl Activity {
    pub fn public_name(&self, preferences: &Preferences, visible: bool) -> Option<String> {
        if !visible || !self.running {
            return None;
        }
        let current = preferences.selection().ok().flatten()?;
        (self.selection.as_ref() == Some(&current)).then_some(current.name)
    }
    fn accept_result(&mut self, selection: &Selection, result: Result<bool, String>) {
        if self.selection.as_ref() != Some(selection) {
            return;
        }
        match result {
            Ok(running) => {
                self.running = running;
                self.error = None;
            }
            Err(error) => {
                self.running = false;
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
            Ok(selection) => selection,
            Err(error) => {
                self.error = Some(error.to_string());
                None
            }
        };
        if self.selection != selection {
            self.selection = selection;
            self.running = false;
            self.next_probe = Some(now + Duration::from_millis(250));
            if let Some(probe) = &self.probe {
                probe.cancelled.store(true, Ordering::Relaxed);
            }
        }
        if let Some(result) = self.probe.as_ref().and_then(Probe::poll) {
            let probe = self.probe.take().expect("A probe returned the result");
            self.accept_result(&probe.selection, result);
            self.next_probe = Some(now + Duration::from_secs(2));
        }
        if self.selection.is_some()
            && self.probe.is_none()
            && self.next_probe.is_none_or(|next| now >= next)
        {
            match Probe::start(self.selection.clone().expect("Selection was checked")) {
                Ok(probe) => self.probe = Some(probe),
                Err(error) => {
                    self.running = false;
                    self.error = Some(format!("Не удалось проверить игру: {error:#}"));
                    self.next_probe = Some(now + Duration::from_secs(2));
                }
            }
        }
        let published = self.public_name(preferences, visible);
        let changed = published != self.last_public_name;
        self.last_public_name = published;
        changed
    }
}

#[cfg(test)]
mod tests;
