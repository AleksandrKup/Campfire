use super::CaptureSource;
use anyhow::{Context, Result};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::Win32::{
    Foundation::{FILETIME, HANDLE, HWND, STILL_ACTIVE},
    System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

pub struct PreparedSource {
    window: Option<WindowTarget>,
}

struct WindowTarget {
    window: usize,
    process_id: u32,
    created: u64,
    process: OwnedHandle,
}

fn window_process(window: usize) -> Result<u32> {
    let mut process_id = 0;
    unsafe {
        GetWindowThreadProcessId(HWND(window as *mut _), Some(&mut process_id));
    }
    anyhow::ensure!(
        process_id != 0,
        "Окно приложения закрыто. Выбери источник звука заново"
    );
    Ok(process_id)
}

fn process_created(process: &OwnedHandle) -> Result<u64> {
    let handle = HANDLE(process.as_raw_handle());
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let mut exit_code = 0;
    unsafe {
        GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user)?;
        GetExitCodeProcess(handle, &mut exit_code)?;
    }
    anyhow::ensure!(exit_code == STILL_ACTIVE.0 as u32, "Приложение завершено");
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

impl WindowTarget {
    fn capture(identifier: &str) -> Result<Self> {
        let window = identifier
            .strip_prefix("window:")
            .unwrap_or(identifier)
            .parse::<usize>()?;
        Self::from_window(window)
    }

    fn from_window(window: usize) -> Result<Self> {
        let process_id = window_process(window)?;
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id)? };
        let process = unsafe { OwnedHandle::from_raw_handle(handle.0) };
        let created = process_created(&process)?;
        anyhow::ensure!(
            window_process(window)? == process_id,
            "Выбранное приложение изменилось. Выбери его окно заново"
        );
        Ok(Self {
            window,
            process_id,
            created,
            process,
        })
    }

    fn validate(&self) -> Result<()> {
        let matches = Self::from_window(self.window).is_ok_and(|current| {
            current.process_id == self.process_id && current.created == self.created
        }) && process_created(&self.process).is_ok();
        anyhow::ensure!(
            matches,
            "Выбранное приложение изменилось или закрылось. Выбери его окно заново"
        );
        Ok(())
    }
}

impl CaptureSource {
    pub(super) fn prepare(self) -> Result<PreparedSource> {
        let window = match self {
            Self::AllApplications => None,
            Self::Window(identifier) => {
                let window = WindowTarget::capture(&identifier)
                    .context("Не удалось проверить выбранное приложение. Выбери его окно заново")?;
                anyhow::ensure!(
                    window.process_id != std::process::id(),
                    "Звук Campfire не передаётся. Выбери другое приложение"
                );
                Some(window)
            }
        };
        Ok(PreparedSource { window })
    }
}

impl PreparedSource {
    pub(crate) fn target(&self) -> Result<(u32, bool)> {
        match &self.window {
            Some(window) => {
                window.validate()?;
                Ok((window.process_id, true))
            }
            None => Ok((std::process::id(), false)),
        }
    }
}

#[cfg(feature = "test-support")]
pub(super) mod fixture_cases {
    use super::super::{Source, resolve_source};
    use super::*;
    use campfire_application::screen_share::ScreenAudioSelection as SourceSelection;

    pub fn prepared_window_rejects_changed_owner_identity_and_closed_window() -> Result<()> {
        use windows::{
            Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_STYLE,
            },
            core::w,
        };
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let window = TestWindow(unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("Campfire audio identity fixture"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?
        });
        let identifier = format!("window:{}", window.0.0 as usize);
        // Inspect our own message-only window without opening an audio device.
        let mut target = WindowTarget::capture(&identifier)?;
        assert_eq!(target.process_id, std::process::id());
        target.validate()?;
        target.created = target.created.wrapping_add(1);
        assert!(target.validate().is_err());
        target.created = target.created.wrapping_sub(1);
        target.process_id ^= 1;
        assert!(target.validate().is_err());
        target.process_id ^= 1;
        assert!(CaptureSource::Window(identifier).prepare().is_err());
        drop(window);
        let prepared = PreparedSource {
            window: Some(target),
        };
        assert!(
            prepared
                .target()
                .err()
                .unwrap()
                .to_string()
                .contains("Выбери его окно заново")
        );
        Ok(())
    }

    pub fn source_selection_never_falls_back_from_an_unselected_application_to_all_audio() {
        let video = Source::Window("window:123".into());
        assert_eq!(
            resolve_source(SourceSelection::FollowVideo, &video, None).unwrap(),
            CaptureSource::Window("window:123".into())
        );
        assert_eq!(
            resolve_source(SourceSelection::AllApplications, &video, None).unwrap(),
            CaptureSource::AllApplications
        );
        assert!(resolve_source(SourceSelection::OtherWindow, &video, None).is_err());
        assert_eq!(
            resolve_source(
                SourceSelection::OtherWindow,
                &Source::Display(None),
                Some("window:456")
            )
            .unwrap(),
            CaptureSource::Window("window:456".into())
        );
        for selection in SourceSelection::ALL {
            let restored: SourceSelection =
                serde_json::from_str(&serde_json::to_string(&selection).unwrap()).unwrap();
            assert!(restored == selection);
        }
    }
}
