use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    Win32::{
        Foundation::{ERROR_NO_MORE_FILES, HANDLE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
    },
    core::{HRESULT, PWSTR},
};

pub(super) fn is_running(executable: &Path, cancelled: &AtomicBool) -> Result<bool> {
    ensure!(!cancelled.load(Ordering::Relaxed), "Проверка остановлена");
    let selected = executable
        .canonicalize()
        .context("Выбранный EXE недоступен")?;
    ensure!(!cancelled.load(Ordering::Relaxed), "Проверка остановлена");
    let basename = selected
        .file_name()
        .context("Нет имени EXE")?
        .to_string_lossy();
    let mut own_session = 0;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut own_session) }?;
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?;
    // Both successful Win32 calls return owned, non-null, non-sentinel handles.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot.0) };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut next = unsafe { Process32FirstW(HANDLE(snapshot.as_raw_handle()), &mut entry) };
    for _ in 0..16_384 {
        if let Err(error) = next {
            if error.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) {
                return Ok(false);
            }
            return Err(error.into());
        }
        ensure!(!cancelled.load(Ordering::Relaxed), "Проверка остановлена");
        let end = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        if String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case(&basename)
            && matches_process(entry.th32ProcessID, own_session, &selected)
        {
            return Ok(true);
        }
        next = unsafe { Process32NextW(HANDLE(snapshot.as_raw_handle()), &mut entry) };
    }
    anyhow::bail!("Слишком много процессов для одной проверки")
}

pub(super) fn is_current_session_image(id: u32, executable: &Path) -> bool {
    let mut session = 0;
    let Ok(selected) = executable.canonicalize() else {
        return false;
    };
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.is_ok()
        && matches_process(id, session, &selected)
}

fn matches_process(id: u32, own_session: u32, selected: &Path) -> bool {
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }) else {
        return false;
    };
    let handle = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut session = 0;
    // Hold the process handle while checking its session and exact image path.
    if unsafe { ProcessIdToSessionId(id, &mut session) }.is_err() || session != own_session {
        return false;
    }
    let mut buffer = vec![0; 32768];
    let mut length = buffer.len() as u32;
    if unsafe {
        QueryFullProcessImageNameW(
            HANDLE(handle.as_raw_handle()),
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .is_err()
    {
        return false;
    }
    let image = std::path::PathBuf::from(OsString::from_wide(&buffer[..length as usize]));
    image.canonicalize().is_ok_and(|path| path == selected)
}
