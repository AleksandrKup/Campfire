//! Read-only current-process sampling shared by explicit resource fixtures.
#[cfg(windows)]
pub(crate) mod handle_types;
use anyhow::Result;
#[cfg(windows)]
use anyhow::ensure;
use serde::Serialize;
use std::time::Instant;
#[cfg(windows)]
use windows::Win32::{
    Foundation::FILETIME,
    System::{
        ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
    },
};

#[derive(Clone, Serialize)]
pub(crate) struct ProcessSample {
    pub(crate) round: u16,
    pub(crate) elapsed_milliseconds: u128,
    pub(crate) handles: u32,
    pub(crate) private_bytes: usize,
    pub(crate) working_set_bytes: usize,
    pub(crate) processor_milliseconds: u64,
}
impl ProcessSample {
    #[cfg(windows)]
    pub(crate) fn read(round: u16, started: Instant) -> Result<Self> {
        let process = unsafe { GetCurrentProcess() };
        let mut handles = 0;
        unsafe { GetProcessHandleCount(process, &mut handles) }?;
        let mut memory = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let size = memory.cb;
        ensure!(
            unsafe {
                K32GetProcessMemoryInfo(
                    process,
                    (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX)
                        .cast::<PROCESS_MEMORY_COUNTERS>(),
                    size,
                )
            }
            .as_bool(),
            "Не удалось получить память тестового процесса"
        );
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }?;
        let ticks =
            |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        Ok(Self {
            round,
            elapsed_milliseconds: started.elapsed().as_millis(),
            handles,
            private_bytes: memory.PrivateUsage,
            working_set_bytes: memory.WorkingSetSize,
            processor_milliseconds: ticks(kernel).saturating_add(ticks(user)) / 10_000,
        })
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn read(round: u16, started: Instant) -> Result<Self> {
        use rustix::time::{ClockId, clock_gettime};
        use std::fs;

        fn metrics(input: &str, key: &str) -> Result<usize> {
            Ok(input
                .lines()
                .find_map(|line| line.strip_prefix(key))
                .and_then(|value| value.split_whitespace().next())
                .ok_or_else(|| anyhow::anyhow!("Missing {key} in /proc/self"))?
                .parse::<usize>()?
                * 1024)
        }

        let memory = fs::read_to_string("/proc/self/smaps_rollup")?;
        let cpu = clock_gettime(ClockId::ProcessCPUTime);
        Ok(Self {
            round,
            elapsed_milliseconds: started.elapsed().as_millis(),
            handles: fs::read_dir("/proc/self/fd")?.count().try_into()?,
            private_bytes: metrics(&memory, "Private_Clean:")?
                + metrics(&memory, "Private_Dirty:")?,
            working_set_bytes: metrics(&memory, "Rss:")?,
            processor_milliseconds: (cpu.tv_sec as u64) * 1000 + (cpu.tv_nsec as u64) / 1_000_000,
        })
    }
}

#[test]
fn current_process_sampling_preserves_the_transport_report_contract() {
    let sample = ProcessSample::read(41, Instant::now()).unwrap();
    assert!(sample.handles > 0);
    assert!(sample.private_bytes > 0 && sample.working_set_bytes > 0);
    let encoded = serde_json::to_value(&sample).unwrap();
    let fields: std::collections::BTreeSet<_> = encoded
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        std::collections::BTreeSet::from([
            "round",
            "elapsed_milliseconds",
            "handles",
            "private_bytes",
            "working_set_bytes",
            "processor_milliseconds",
        ])
    );
    assert_eq!(encoded["round"], 41);
}

/// Counts only this process's threads; the Toolhelp handle is closed before return.
#[cfg(windows)]
pub(crate) fn current_process_thread_count() -> Result<u32> {
    use windows::{
        Win32::{
            Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE},
            System::{
                Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                    Thread32Next,
                },
                Threading::GetCurrentProcessId,
            },
        },
        core::HRESULT,
    };
    struct Snapshot(HANDLE);
    impl Drop for Snapshot {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let snapshot = Snapshot(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }?);
    let own_process = unsafe { GetCurrentProcessId() };
    let mut entry = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    unsafe { Thread32First(snapshot.0, &mut entry) }?;
    let mut count = 0;
    loop {
        if entry.th32OwnerProcessID == own_process {
            count += 1;
        }
        match unsafe { Thread32Next(snapshot.0, &mut entry) } {
            Ok(()) => {}
            Err(error) if error.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) => break,
            Err(error) => return Err(error.into()),
        }
    }
    ensure!(count > 0, "Не удалось подтвердить потоки текущего процесса");
    Ok(count)
}

#[cfg(target_os = "linux")]
pub(crate) fn current_process_thread_count() -> Result<u32> {
    Ok(std::fs::read_dir("/proc/self/task")?.count().try_into()?)
}

#[test]
fn current_process_thread_sampling_returns_a_live_count() {
    assert!(current_process_thread_count().unwrap() > 0);
}
