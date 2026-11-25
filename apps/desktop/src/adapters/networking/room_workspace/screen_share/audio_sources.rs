use crate::media::desktop_audio::PreparedSource;
use campfire_application::{
    capture_catalog::SourceList,
    screen_share::{AudioApplicationId, Error},
};
use std::sync::mpsc::SyncSender;

pub(in super::super) type ApplicationList = Result<SourceList<AudioApplicationId>, Error>;
pub(in super::super) type Completion = SyncSender<ApplicationList>;

pub(super) fn available() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use crate::media::desktop_audio::source::{
        AudioApplication, DesktopScreenAudioCatalog, ScanApplications,
    };
    use campfire_application::{
        capture_catalog::CaptureJob,
        devices::{ScreenAudioApplication, ScreenAudioCatalog},
    };

    #[derive(Default)]
    pub(in crate::networking::room_workspace) struct Applications {
        scanning: Option<(ScanApplications, Completion)>,
        applications: Vec<AudioApplication>,
        revision: u64,
    }

    impl Applications {
        pub(in crate::networking::room_workspace) fn refresh(&mut self, completion: Completion) {
            if !available() {
                let _ = completion.try_send(Err(Error::Audio));
                return;
            }
            self.applications.clear();
            match DesktopScreenAudioCatalog.scan(|| {}) {
                Ok(scan) => self.scanning = Some((scan, completion)),
                Err(error) => {
                    eprintln!("screen audio applications: {error:#}");
                    let _ = completion.try_send(Err(Error::Audio));
                }
            }
        }

        pub(in crate::networking::room_workspace) fn poll(&mut self) {
            let Some((scan, completion)) = &self.scanning else {
                return;
            };
            let result = match scan.poll() {
                Ok(None) => return,
                Ok(Some(applications)) => {
                    self.revision = self.revision.wrapping_add(1);
                    self.applications = applications;
                    Ok(self
                        .applications
                        .iter()
                        .enumerate()
                        .map(|(index, app)| {
                            (
                                app.name().to_owned(),
                                AudioApplicationId {
                                    revision: self.revision,
                                    index,
                                },
                            )
                        })
                        .collect())
                }
                Err(error) => {
                    eprintln!("screen audio applications: {error:#}");
                    Err(Error::Audio)
                }
            };
            let _ = completion.try_send(result);
            self.scanning = None;
        }

        pub(in crate::networking::room_workspace) fn prepare(
            &self,
            selection: AudioApplicationId,
        ) -> Result<PreparedSource, Error> {
            self.applications
                .get(selection.index)
                .filter(|_| selection.revision == self.revision)
                .ok_or(Error::Audio)?
                .prepare()
                .map_err(|error| {
                    eprintln!("screen audio application: {error:#}");
                    Error::Audio
                })
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;

    #[derive(Default)]
    pub(in crate::networking::room_workspace) struct Applications;

    impl Applications {
        pub(in crate::networking::room_workspace) fn refresh(&mut self, completion: Completion) {
            let _ = completion.try_send(Err(Error::Audio));
        }

        pub(in crate::networking::room_workspace) fn poll(&mut self) {}

        pub(in crate::networking::room_workspace) fn prepare(
            &self,
            _: AudioApplicationId,
        ) -> Result<PreparedSource, Error> {
            Err(Error::Audio)
        }
    }
}

pub(in super::super) use platform::Applications;
