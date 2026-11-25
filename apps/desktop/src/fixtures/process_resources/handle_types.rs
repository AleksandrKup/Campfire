//! Counts only this process's kernel-object categories. Never requests names or memory.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use windows::Win32::{
    Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
    System::{Diagnostics::ProcessSnapshotting::*, Threading::GetCurrentProcess},
};

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct HandleTypes {
    pub(crate) processes: u32,
    pub(crate) threads: u32,
    pub(crate) mutexes: u32,
    pub(crate) events: u32,
    pub(crate) sections: u32,
    pub(crate) semaphores: u32,
    pub(crate) other: u32,
}
struct Snapshot(HPSS);
impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = unsafe { PssFreeSnapshot(GetCurrentProcess(), self.0) };
    }
}
struct WalkMarker(HPSSWALK);
impl Drop for WalkMarker {
    fn drop(&mut self) {
        let _ = unsafe { PssWalkMarkerFree(self.0) };
    }
}
fn checked(status: u32, operation: &str) -> Result<()> {
    if status != ERROR_SUCCESS.0 {
        return Err(std::io::Error::from_raw_os_error(status as i32)).context(operation.to_owned());
    }
    Ok(())
}
impl HandleTypes {
    pub(crate) fn read() -> Result<Self> {
        let mut handle = HPSS::default();
        checked(
            unsafe {
                PssCaptureSnapshot(
                    GetCurrentProcess(),
                    PSS_CAPTURE_HANDLES
                        | PSS_CAPTURE_HANDLE_BASIC_INFORMATION
                        | PSS_CAPTURE_HANDLE_TYPE_SPECIFIC_INFORMATION,
                    None,
                    &mut handle,
                )
            },
            "Получение типов дескрипторов тестового процесса",
        )?;
        let snapshot = Snapshot(handle);
        let mut marker = HPSSWALK::default();
        checked(
            unsafe { PssWalkMarkerCreate(None, &mut marker) },
            "Создание обхода дескрипторов",
        )?;
        let marker = WalkMarker(marker);
        let mut result = Self::default();
        for _ in 0..1_000_000 {
            let mut entry = PSS_HANDLE_ENTRY::default();
            let status = unsafe {
                PssWalkSnapshot(
                    snapshot.0,
                    PSS_WALK_HANDLES,
                    marker.0,
                    Some(std::slice::from_raw_parts_mut(
                        (&mut entry as *mut PSS_HANDLE_ENTRY).cast(),
                        std::mem::size_of::<PSS_HANDLE_ENTRY>(),
                    )),
                )
            };
            if status == ERROR_NO_MORE_ITEMS.0 {
                return Ok(result);
            }
            checked(status, "Чтение категории дескриптора")?;
            let count = if entry.Flags.contains(PSS_HANDLE_HAVE_TYPE) {
                match entry.ObjectType {
                    PSS_OBJECT_TYPE_PROCESS => &mut result.processes,
                    PSS_OBJECT_TYPE_THREAD => &mut result.threads,
                    PSS_OBJECT_TYPE_MUTANT => &mut result.mutexes,
                    PSS_OBJECT_TYPE_EVENT => &mut result.events,
                    PSS_OBJECT_TYPE_SECTION => &mut result.sections,
                    PSS_OBJECT_TYPE_SEMAPHORE => &mut result.semaphores,
                    _ => &mut result.other,
                }
            } else {
                &mut result.other
            };
            *count = count
                .checked_add(1)
                .context("Переполнение числа дескрипторов")?;
        }
        anyhow::bail!("Слишком много дескрипторов для диагностического обхода")
    }
}

#[test]
fn process_handle_categories_detect_owned_events_without_exporting_identifiers() -> Result<()> {
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::CreateEventW,
    };
    struct Event(HANDLE);
    impl Drop for Event {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let events: Vec<_> = (0..24)
        .map(|_| unsafe { CreateEventW(None, true, false, None) }.map(Event))
        .collect::<windows::core::Result<_>>()?;
    let counts = HandleTypes::read()?;
    ensure!(
        counts.events >= events.len() as u32,
        "Снимок не различает созданные события"
    );
    let encoded = serde_json::to_value(&counts)?;
    let keys: std::collections::BTreeSet<_> = encoded
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        std::collections::BTreeSet::from([
            "processes",
            "threads",
            "mutexes",
            "events",
            "sections",
            "semaphores",
            "other"
        ])
    );
    assert!(
        encoded
            .as_object()
            .unwrap()
            .values()
            .all(serde_json::Value::is_u64)
    );
    Ok(())
}

#[test]
#[ignore = "Explicit isolated stability check of the handle-category sampler"]
fn repeated_snapshots_release_their_kernel_handles() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    use crate::process_resources::ProcessSample;
    let started = std::time::Instant::now();
    for _ in 0..8 {
        HandleTypes::read()?;
    }
    let before = ProcessSample::read(0, started)?;
    for _ in 0..64 {
        HandleTypes::read()?;
    }
    let after = ProcessSample::read(1, started)?;
    println!(
        "PSS sampler handle count before={}, after={}",
        before.handles, after.handles
    );
    ensure!(
        after.handles <= before.handles.saturating_add(2),
        "Снимки сами удерживают дескрипторы"
    );
    Ok(())
}
