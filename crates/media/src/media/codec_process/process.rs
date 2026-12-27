use super::{Command as Request, Reply, channel};
use anyhow::{Context, Result, ensure};
#[cfg(windows)]
use std::{
    io::Write,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
};
use std::{
    io::{PipeReader, PipeWriter},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE},
    System::{
        JobObjects::*,
        Threading::{CREATE_NO_WINDOW, GetCurrentProcess},
    },
};

struct Worker {
    process: Child,
    #[cfg(windows)]
    job: Option<OwnedHandle>,
}
impl Worker {
    fn finish(self) {
        // Closing stdin lets the worker drop WGC, Media Foundation and shared
        // textures normally. The job bounds cancellation if a driver stalls.
        #[cfg(windows)]
        unsafe {
            windows::Win32::System::Threading::WaitForSingleObject(
                HANDLE(self.process.as_raw_handle()),
                300,
            );
        }
        #[cfg(target_os = "linux")]
        {
            use rustix::{
                event::{PollFd, PollFlags, Timespec, poll},
                process::{Pid, PidfdFlags, pidfd_open},
            };
            if let Some(pid) = Pid::from_raw(self.process.id() as i32)
                && let Ok(process) = pidfd_open(pid, PidfdFlags::empty())
            {
                let _ = poll(
                    &mut [PollFd::new(&process, PollFlags::IN)],
                    Some(&Timespec {
                        tv_sec: 0,
                        tv_nsec: 300_000_000,
                    }),
                );
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        #[cfg(windows)]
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
pub struct Control(Arc<Mutex<State>>);
impl Control {
    #[cfg(all(feature = "test-support", windows))]
    pub(crate) fn worker_id(&self) -> Option<u32> {
        self.0
            .lock()
            .unwrap()
            .worker
            .as_ref()
            .map(|worker| worker.process.id())
    }

    #[cfg(all(feature = "test-support", windows))]
    pub(crate) fn worker_handle(&self) -> Result<OwnedHandle> {
        use std::os::windows::io::AsHandle;
        let state = self.0.lock().unwrap();
        let worker = state.worker.as_ref().context("No active codec worker")?;
        Ok(worker.process.as_handle().try_clone_to_owned()?)
    }

    pub(super) fn retire(&self) {
        let worker = self.0.lock().unwrap().worker.take();
        drop(worker);
    }
    pub fn stop(&self) {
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
        #[cfg(feature = "test-support")]
        if campfire_networking::test_support::fixture_host_installed() {
            command.env("CAMPFIRE_TEST_CODEC_PIPE", "1").args([
                "--exact",
                "media::codec_process::worker_entry",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ]);
        } else {
            command.arg(super::WORKER_ARGUMENT);
        }
        #[cfg(not(feature = "test-support"))]
        command.arg(super::WORKER_ARGUMENT);
        let (output, writer) = std::io::pipe()?;
        let (worker, input) = spawn_worker(command, writer)?;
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
}

#[cfg(windows)]
fn spawn_worker(mut command: Command, writer: PipeWriter) -> Result<(Worker, ChildStdin)> {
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
    Ok((worker, input))
}

#[cfg(target_os = "linux")]
fn spawn_worker(mut command: Command, writer: PipeWriter) -> Result<(Worker, ChildStdin)> {
    use rustix::{
        io::{FdFlags, fcntl_setfd},
        process::{Signal, getpid, getppid, set_parent_process_death_signal},
    };
    use std::os::{fd::AsRawFd, unix::process::CommandExt};

    let parent = getpid();
    command.env("CAMPFIRE_CODEC_PIPE_FD", writer.as_raw_fd().to_string());
    // The response pipe stays private to this child. Libtest may write to stdout.
    unsafe {
        command.pre_exec(move || {
            set_parent_process_death_signal(Some(Signal::KILL))?;
            if getppid() != Some(parent) {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            Ok(fcntl_setfd(&writer, FdFlags::empty())?)
        });
    }
    let mut worker = Worker {
        process: command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    };
    let input = worker.process.stdin.take().context("Нет канала кодека")?;
    Ok((worker, input))
}

impl Client {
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
            if let Reply::Error {
                capture,
                detail,
                decoder_backend,
            } = reply
            {
                if decoder_backend {
                    return Err(crate::media::video::codec::DecoderBackendFailure(
                        anyhow::Error::msg(detail),
                    )
                    .into());
                }
                return Err(match capture {
                    Some(cause) => {
                        campfire_application::screen_share::CaptureError { cause, detail }.into()
                    }
                    None => anyhow::Error::msg(detail),
                });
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
