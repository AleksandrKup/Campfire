//! Read-only current-process sampling shared by explicit resource fixtures.
use anyhow::{Result, ensure};
use serde::Serialize;
use std::time::Instant;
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
