use anyhow::{Context, Result, ensure};
use rustix::process::{Pid, geteuid, getsid};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) fn is_running(executable: &Path, cancelled: &AtomicBool) -> Result<bool> {
    let selected = fs::metadata(executable).context("Выбранная игра недоступна")?;
    ensure!(selected.is_file(), "Выбранный путь не является файлом");
    let session = getsid(None)?;
    let owner = geteuid().as_raw();
    for (index, directory) in fs::read_dir("/proc")?.enumerate() {
        ensure!(index < 16_384, "Слишком много процессов для одной проверки");
        ensure!(!cancelled.load(Ordering::Relaxed), "Проверка остановлена");
        let directory = directory?;
        let Some(pid) = directory
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<i32>().ok())
            .and_then(Pid::from_raw)
        else {
            continue;
        };
        // Kernel threads have no executable and can report session ID zero.
        let Ok(image) = fs::metadata(directory.path().join("exe")) else {
            continue;
        };
        if image.dev() == selected.dev()
            && image.ino() == selected.ino()
            && directory
                .metadata()
                .is_ok_and(|process| process.uid() == owner)
            && getsid(Some(pid)) == Ok(session)
        {
            return Ok(true);
        }
    }
    Ok(false)
}
