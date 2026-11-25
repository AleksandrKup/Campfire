use crate::localization::tr;
use crate::media::desktop_audio::AudioApplication;

type AudioApplications = anyhow::Result<Vec<AudioApplication>>;

#[derive(Default)]
pub(in crate::app) struct WaylandAudioApps {
    applications: Vec<AudioApplication>,
    selected: Option<usize>,
    loading: Option<std::sync::mpsc::Receiver<AudioApplications>>,
    notice: Option<String>,
}

#[cfg(target_os = "linux")]
impl WaylandAudioApps {
    pub(super) fn draw(&mut self, interface: &mut eframe::egui::Ui) {
        if let Some(result) = self
            .loading
            .as_ref()
            .and_then(|receiver| match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                    tr!(could_not_read_the_application_list)
                ))),
            })
        {
            self.loading = None;
            match result {
                Ok(applications) => {
                    if applications.is_empty() {
                        self.notice = Some(
                            tr!(no_applications_are_playing_audio_start_playback_in_an).into(),
                        );
                    }
                    self.applications = applications;
                }
                Err(error) => self.notice = Some(error.to_string()),
            }
        }
        if interface
            .add_enabled(
                self.loading.is_none(),
                eframe::egui::Button::new(tr!(refresh_application_list)),
            )
            .clicked()
        {
            self.selected = None;
            self.applications.clear();
            self.notice = None;
            let (sender, receiver) = std::sync::mpsc::channel();
            let context = interface.ctx().clone();
            match std::thread::Builder::new().spawn(move || {
                let _ = sender.send(crate::media::desktop_audio::audio_applications());
                context.request_repaint();
            }) {
                Ok(_) => self.loading = Some(receiver),
                Err(error) => self.notice = Some(error.to_string()),
            }
        }
        if self.loading.is_some() {
            interface.spinner();
        }
        if let Some(notice) = &self.notice {
            interface.label(notice);
        }
        eframe::egui::ScrollArea::vertical()
            .id_salt("wayland_audio_applications")
            .max_height(90.0)
            .show(interface, |interface| {
                for (index, application) in self.applications.iter().enumerate() {
                    interface.selectable_value(&mut self.selected, Some(index), &application.name);
                }
            });
    }

    pub(super) fn prepare(&self) -> anyhow::Result<crate::media::desktop_audio::PreparedSource> {
        self.selected
            .and_then(|index| self.applications.get(index))
            .ok_or_else(|| anyhow::anyhow!(tr!(choose_an_app_to_share_audio_from)))?
            .prepare()
    }
}
