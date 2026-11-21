use super::{Command as Request, Reply, channel};
use anyhow::{Context, Result, ensure};
use std::{
    io::{PipeReader, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
};
use windows::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE},
    System::{
        JobObjects::*,
        Threading::{CREATE_NO_WINDOW, GetCurrentProcess},
    },
};

struct Worker {
    process: Child,
    job: Option<OwnedHandle>,
}
impl Worker {
    fn finish(self) {
        // Closing stdin lets the worker drop WGC, Media Foundation and shared
        // textures normally. The job bounds cancellation if a driver stalls.
        unsafe {
            windows::Win32::System::Threading::WaitForSingleObject(
                HANDLE(self.process.as_raw_handle()),
                300,
            );
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.job.take();
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[derive(Default)]
struct State {
    stopped: bool,
    worker: Option<Worker>,
}

#[derive(Default, Clone)]
pub(crate) struct Control(Arc<Mutex<State>>);
impl Control {
    #[cfg(test)]
    pub(crate) fn interrupt_fixture(&self) {
        self.retire();
    }
    pub(super) fn retire(&self) {
        let worker = self.0.lock().unwrap().worker.take();
        drop(worker);
    }
    pub(crate) fn stop(&self) {
        let worker = {
            let mut state = self.0.lock().unwrap();
            state.stopped = true;
            state.worker.take()
        };
        if let Some(worker) = worker {
            worker.finish();
        }
    }
}

pub(crate) struct Client {
    input: Option<ChildStdin>,
    output: PipeReader,
    watchdog: Option<super::watchdog::Watchdog>,
    control: Control,
}
impl Client {
    pub(crate) fn start(control: &Control) -> Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        #[cfg(not(test))]
        command.arg("--campfire-codec-worker");
        #[cfg(test)]
        command.env("CAMPFIRE_TEST_CODEC_PIPE", "1").args([
            "--exact",
            "media::codec_process::worker_entry",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ]);
        let (output, writer) = std::io::pipe()?;
        let mut worker = Worker {
            process: command
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()?,
            job: None,
        };
        let process = HANDLE(worker.process.as_raw_handle());
        unsafe {
            let job = CreateJobObjectW(None, None)?;
            worker.job = Some(OwnedHandle::from_raw_handle(job.0));
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &raw const limits as _,
                std::mem::size_of_val(&limits) as u32,
            )?;
            AssignProcessToJobObject(job, process)?;
        }
        let mut remote = HANDLE::default();
        unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                HANDLE(writer.as_raw_handle()),
                process,
                &mut remote,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )?
        };
        let mut input = worker.process.stdin.take().context("Нет канала кодека")?;
        input.write_all(&(remote.0 as usize).to_le_bytes())?;
        let mut state = control.0.lock().unwrap();
        ensure!(
            !state.stopped && state.worker.is_none(),
            "Сеанс кодека закрыт"
        );
        state.worker = Some(worker);
        Ok(Self {
            input: Some(input),
            output,
            control: control.clone(),
            watchdog: Some(super::watchdog::Watchdog::start(control.clone())),
        })
    }
    pub(crate) fn call(&mut self, command: &Request, data: &[u8]) -> Result<(Reply, Vec<u8>)> {
        let watchdog = self.watchdog.as_ref().unwrap();
        watchdog.active(true);
        let result = (|| {
            channel::send(
                self.input.as_mut().context("Канал кодека закрыт")?,
                command,
                data,
            )?;
            let (reply, data) = channel::receive(&mut self.output)?;
            if let Reply::Error(message) = reply {
                anyhow::bail!("{message}")
            }
            Ok((reply, data))
        })();
        watchdog.active(false);
        result
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.input.take();
        self.watchdog.take();
        let worker = self.control.0.lock().unwrap().worker.take();
        if let Some(worker) = worker {
            worker.finish();
        }
    }
}
