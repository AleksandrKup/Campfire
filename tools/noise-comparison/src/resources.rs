use anyhow::{Result, ensure};
use serde::Serialize;

#[derive(Clone, Copy, Serialize)]
pub struct Memory {
    resident_bytes: u64,
    peak_resident_bytes: u64,
}

#[cfg(windows)]
pub fn cpu_seconds() -> Result<f64> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    let mut creation: FILETIME = unsafe { std::mem::zeroed() };
    let mut exit = creation;
    let mut kernel = creation;
    let mut user = creation;
    ensure!(
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        } != 0,
        "GetProcessTimes failed"
    );
    let ticks = |time: FILETIME| {
        ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) as f64
    };
    Ok((ticks(kernel) + ticks(user)) * 1e-7)
}

#[cfg(target_os = "linux")]
pub fn cpu_seconds() -> Result<f64> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    ensure!(
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0,
        "getrusage failed"
    );
    Ok((usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) as f64
        + (usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) as f64 * 1e-6)
}

#[cfg(windows)]
pub fn memory() -> Result<Memory> {
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut counters: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of_val(&counters) as u32;
    ensure!(
        unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                counters.cb,
            )
        } != 0,
        "GetProcessMemoryInfo failed"
    );
    Ok(Memory {
        resident_bytes: counters.WorkingSetSize as u64,
        peak_resident_bytes: counters.PeakWorkingSetSize as u64,
    })
}

#[cfg(target_os = "linux")]
pub fn memory() -> Result<Memory> {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    ensure!(
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0,
        "getrusage failed"
    );
    let status = std::fs::read_to_string("/proc/self/statm")?;
    let resident_pages: u64 = status.split_whitespace().nth(1).unwrap().parse()?;
    Ok(Memory {
        resident_bytes: resident_pages * unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64,
        peak_resident_bytes: usage.ru_maxrss as u64 * 1024,
    })
}

#[cfg(windows)]
pub fn pin_cpu(index: usize) -> Result<()> {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessAffinityMask};
    ensure!(
        unsafe { SetProcessAffinityMask(GetCurrentProcess(), 1usize << index) } != 0,
        "Cannot pin benchmark CPU"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn pin_cpu(index: usize) -> Result<()> {
    let mut mask: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    unsafe {
        libc::CPU_ZERO(&mut mask);
        libc::CPU_SET(index, &mut mask);
    }
    ensure!(
        unsafe { libc::sched_setaffinity(0, std::mem::size_of_val(&mask), &mask) } == 0,
        "Cannot pin benchmark CPU"
    );
    Ok(())
}
