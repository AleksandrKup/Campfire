use super::{Controller, DesktopRoomWorkspace, Intent};
use campfire_application::diagnostics::{
    AudioSnapshot, Error, ScreenSnapshot, SessionSnapshot, Snapshot, Workspace,
};
use std::{
    collections::HashSet,
    path::PathBuf,
    thread::{self, JoinHandle},
};
use tokio::sync::oneshot;

type Complete = oneshot::Sender<Result<PathBuf, Error>>;

pub(super) enum Command {
    Export {
        loaded_messages_count: usize,
        complete: Complete,
    },
    Reveal(Complete),
}

impl Workspace for DesktopRoomWorkspace {
    fn export_diagnostics(
        &mut self,
        loaded_messages_count: usize,
    ) -> impl Future<Output = Result<PathBuf, Error>> + Send + 'static {
        self.diagnostics_task(move |complete| Command::Export {
            loaded_messages_count,
            complete,
        })
    }

    fn reveal_diagnostics(&mut self) -> impl Future<Output = Result<(), Error>> + Send + 'static {
        let task = self.diagnostics_task(Command::Reveal);
        async move { task.await.map(|_| ()) }
    }
}

impl DesktopRoomWorkspace {
    fn diagnostics_task(
        &self,
        command: impl FnOnce(Complete) -> Command,
    ) -> impl Future<Output = Result<PathBuf, Error>> + Send + 'static {
        let (complete, result) = oneshot::channel();
        let queued = self.queue(Intent::Diagnostics(command(complete)));
        async move {
            queued.map_err(Error::Queue)?;
            result.await.unwrap_or(Err(Error::WorkerStopped))
        }
    }
}

struct Job {
    worker: JoinHandle<Result<PathBuf, Error>>,
    complete: Complete,
    is_export: bool,
}

pub(super) struct Diagnostics {
    application_version: &'static str,
    job: Option<Job>,
    last_report: Option<PathBuf>,
}

impl Diagnostics {
    pub(super) fn new(application_version: &'static str) -> Self {
        Self {
            application_version,
            job: None,
            last_report: None,
        }
    }

    fn start(
        &mut self,
        complete: Complete,
        is_export: bool,
        work: impl FnOnce() -> Result<PathBuf, Error> + Send + 'static,
    ) {
        match thread::Builder::new()
            .name("campfire-diagnostics".into())
            .spawn(work)
        {
            Ok(worker) => {
                self.job = Some(Job {
                    worker,
                    complete,
                    is_export,
                })
            }
            Err(error) => {
                eprintln!("diagnostics worker: {error}");
                let _ = complete.send(Err(Error::WorkerStopped));
            }
        }
    }

    pub(super) fn poll(&mut self) {
        if self
            .job
            .as_ref()
            .is_some_and(|job| job.worker.is_finished())
        {
            self.finish();
        }
    }

    pub(super) fn finish_export(&mut self) {
        if self.job.as_ref().is_some_and(|job| job.is_export) {
            self.finish();
        }
    }

    fn finish(&mut self) {
        let Some(job) = self.job.take() else { return };
        let result = job.worker.join().unwrap_or(Err(Error::WorkerStopped));
        if job.is_export
            && let Ok(path) = &result
        {
            self.last_report = Some(path.clone());
        }
        let _ = job.complete.send(result);
    }
}

impl Controller {
    pub(super) fn request_diagnostics(&mut self, command: Command, microphone_check: bool) {
        self.diagnostics.poll();
        if self.diagnostics.job.is_some() {
            let complete = match command {
                Command::Export { complete, .. } | Command::Reveal(complete) => complete,
            };
            let _ = complete.send(Err(Error::Busy));
            return;
        }
        match command {
            Command::Export {
                loaded_messages_count,
                complete,
            } => {
                let snapshot = self.diagnostics_snapshot(loaded_messages_count, microphone_check);
                let settings = self.paths.settings.clone();
                let version = self.diagnostics.application_version;
                self.diagnostics.start(complete, true, move || {
                    campfire_infrastructure::reports::save_diagnostics(&settings, version, snapshot)
                        .map_err(|error| {
                            eprintln!("diagnostics export: {error:#}");
                            Error::Save
                        })
                });
            }
            Command::Reveal(complete) => {
                let Some(path) = self.diagnostics.last_report.clone() else {
                    let _ = complete.send(Err(Error::NoReport));
                    return;
                };
                self.diagnostics.start(complete, false, move || {
                    super::files::reveal(&path).map_err(|error| {
                        eprintln!("diagnostics folder: {error}");
                        Error::Reveal
                    })?;
                    Ok(path)
                });
            }
        }
    }

    fn diagnostics_snapshot(
        &self,
        loaded_messages_count: usize,
        microphone_check: bool,
    ) -> Snapshot {
        let room = self.room.as_ref().filter(|session| session.room.is_some());
        let members = room.map_or(&[][..], |session| session.members.as_slice());
        let voice = room.map_or(self.idle_voice, |session| session.voice.state());
        let (sharing, system_audio_active) =
            room.map_or((false, false), |session| session.sharing.presence());
        let visible_members: HashSet<_> = self.visible_friend_peers().collect();
        let profile = &self.settings;
        let activation = super::voice::processing(profile).activation;
        Snapshot {
            session: SessionSnapshot {
                room_connected: room.is_some(),
                saved_rooms_count: profile.rooms.len(),
                saved_friends_count: profile.friends.len(),
                online_friends_count: profile
                    .friends
                    .iter()
                    .filter(|friend| self.friend_is_online(friend, &visible_members))
                    .count(),
                room_members_count: members.len(),
                voice_members_count: members
                    .iter()
                    .filter(|member| member.presence.voice)
                    .count(),
                loaded_messages_count: if room.is_some() {
                    loaded_messages_count
                } else {
                    0
                },
                active_downloads_count: room
                    .map_or(0, |session| session.transfers.active_downloads()),
                video_players_count: room.map_or(0, |session| session.sharing.player_count()),
            },
            audio: AudioSnapshot {
                voice_connected: voice.channel.is_some(),
                microphone_muted: voice.muted,
                output_muted: voice.deafened,
                input_gain_percent: profile.microphone_gain_percent,
                custom_input_device: !profile.input_device.is_empty(),
                custom_output_device: !profile.output_device.is_empty(),
                push_to_talk: profile.push_to_talk,
                voice_activation_effective: activation.enabled,
                activation_threshold_decibels: activation.threshold_decibels,
                activation_release_milliseconds: activation.release_milliseconds,
                local_microphone_check_active: microphone_check,
            },
            screen: ScreenSnapshot {
                configured_encoder: profile.screen_encoder,
                active_encoder: room.and_then(|session| session.sharing.encoder_backend()),
                sharing,
                system_audio_active,
                configured_frames_per_second: profile.screen_frames_per_second,
                configured_megabits_per_second: profile.screen_bitrate_limit(),
                configured_minimum_mbps: profile.screen_minimum_mbps,
            },
        }
    }
}
