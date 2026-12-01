#[cfg(target_os = "linux")]
use super::start_audio;
use campfire_application::screen_share::{AudioApplicationId, Error};
use campfire_networking::session::RoomConnection;
use campfire_session::platform::{
    AudioApplications, AudioApplicationsCompletion as Completion, AudioStart,
};

pub(super) fn available() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

pub(super) fn applications() -> Box<dyn AudioApplications> {
    #[cfg(target_os = "linux")]
    let applications = platform::Applications::default();
    #[cfg(not(target_os = "linux"))]
    let applications = platform::Applications;
    Box::new(applications)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use campfire_application::{
        capture_catalog::{CaptureJob, SourceLabel},
        devices::{ScreenAudioApplication, ScreenAudioCatalog},
    };
    use campfire_audio::desktop_capture::{
        AudioApplication, DesktopScreenAudioCatalog, ScanApplications,
    };

    #[derive(Default)]
    pub(in crate::room_media) struct Applications {
        scanning: Option<(ScanApplications, Completion)>,
        applications: Vec<AudioApplication>,
        revision: u64,
    }

    impl AudioApplications for Applications {
        fn refresh(&mut self, completion: Completion) {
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

        fn poll(&mut self) {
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
                                SourceLabel::AudioApplication {
                                    name: app.name().map(str::to_owned),
                                    process: app.process_id(),
                                },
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

        fn prepare(
            &self,
            selection: AudioApplicationId,
            connection: &RoomConnection,
        ) -> Result<AudioStart, Error> {
            self.applications
                .get(selection.index)
                .filter(|_| selection.revision == self.revision)
                .ok_or(Error::Audio)?
                .prepare()
                .map(|source| start_audio(source, connection))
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

    pub(in crate::room_media) struct Applications;

    impl AudioApplications for Applications {
        fn refresh(&mut self, completion: Completion) {
            let _ = completion.try_send(Err(Error::Audio));
        }

        fn poll(&mut self) {}

        fn prepare(&self, _: AudioApplicationId, _: &RoomConnection) -> Result<AudioStart, Error> {
            Err(Error::Audio)
        }
    }
}
