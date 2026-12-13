use super::{Controller, DesktopRoomWorkspace, Intent, files};
use crate::{
    profile_import::{self, PreparedProfile},
    profile_settings,
};
use campfire_application::{
    profile::backup::{Error, Event, Passphrase, Preview, Request, Workspace},
    session::{QueueUnavailable, SessionId},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
};
use zeroize::Zeroizing;

pub(super) struct Command(OwnerRequest);

enum OwnerRequest {
    #[cfg(windows)]
    KeyProtection {
        requested: Option<bool>,
        complete: Reply,
    },
    Export {
        passphrase: Passphrase,
        complete: Reply,
    },
    Pick {
        complete: Reply,
    },
    ScheduleRestore {
        prepared: Arc<PreparedProfile>,
        complete: Reply,
    },
}

type Reply = SyncSender<Result<Outcome, Error>>;

enum Outcome {
    #[cfg(windows)]
    KeyProtection(bool),
    Exported(PathBuf),
    Revealed,
    Picked(Option<PathBuf>),
    Inspected(PreparedProfile),
    RestoreScheduled,
}

#[derive(Default)]
pub(super) struct Requests {
    job: Option<Job>,
    selected: Option<PathBuf>,
    prepared: Option<(SessionId, Arc<PreparedProfile>)>,
    exported: Option<PathBuf>,
    restore_scheduled: bool,
}

struct Job {
    result: Receiver<Result<Outcome, Error>>,
    failure: Error,
    preview: bool,
    discarded: bool,
}

impl Workspace for DesktopRoomWorkspace {
    fn request_handoff(
        &mut self,
        request: campfire_application::profile::handoff::Request,
    ) -> Result<(), QueueUnavailable> {
        if self.profile_backup.restore_scheduled || self.profile_backup.job.is_some() {
            return Err(QueueUnavailable::Full);
        }
        self.queue(Intent::Handoff(request))
    }

    fn poll_handoff(&mut self) -> Option<campfire_application::profile::handoff::Event> {
        self.handoff.poll()
    }

    fn session_away(&self) -> bool {
        self.handoff.away
    }

    fn request_backup(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        if self.profile_backup.restore_scheduled {
            return Err(QueueUnavailable::Closed);
        }
        if self.profile_backup.job.is_some() {
            return Err(QueueUnavailable::Full);
        }
        let (complete, result) = mpsc::sync_channel(1);
        let (failure, preview) = match request {
            #[cfg(windows)]
            Request::KeyProtection(requested) => {
                self.queue(Intent::ProfileBackup(Command(
                    OwnerRequest::KeyProtection {
                        requested,
                        complete,
                    },
                )))?;
                (Error::KeyProtection, false)
            }
            Request::Export(passphrase) => {
                self.queue(Intent::ProfileBackup(Command(OwnerRequest::Export {
                    passphrase,
                    complete,
                })))?;
                (Error::Export, false)
            }
            Request::RevealExport => {
                if let Some(path) = self.profile_backup.exported.clone() {
                    spawn(complete, Error::FileAction, move || {
                        files::reveal(&path)?;
                        Ok(Outcome::Revealed)
                    });
                } else {
                    let _ = complete.try_send(Err(Error::FileAction));
                }
                (Error::FileAction, false)
            }
            Request::Pick => {
                self.queue(Intent::ProfileBackup(Command(OwnerRequest::Pick {
                    complete,
                })))?;
                self.profile_backup.selected = None;
                self.profile_backup.prepared = None;
                (Error::FileAction, true)
            }
            Request::Inspect(passphrase) => {
                self.profile_backup.prepared = None;
                if let Some(path) = self
                    .profile_backup
                    .selected
                    .clone()
                    .filter(|_| passphrase.supports_inspection())
                {
                    spawn(complete, Error::Inspect, move || {
                        profile_import::inspect(&path, passphrase.into_secret())
                            .map(Outcome::Inspected)
                    });
                } else {
                    let _ = complete.try_send(Err(Error::Inspect));
                }
                (Error::Inspect, true)
            }
            Request::Restore(ticket) => {
                if let Some((_, prepared)) = self
                    .profile_backup
                    .prepared
                    .as_ref()
                    .filter(|(current, _)| *current == ticket)
                {
                    self.queue(Intent::ProfileBackup(Command(
                        OwnerRequest::ScheduleRestore {
                            prepared: prepared.clone(),
                            complete,
                        },
                    )))?;
                } else {
                    let _ = complete.try_send(Err(Error::Restore));
                }
                (Error::Restore, false)
            }
        };
        self.profile_backup.job = Some(Job {
            result,
            failure,
            preview,
            discarded: false,
        });
        Ok(())
    }

    fn poll_backup(&mut self) -> Option<Result<Event, Error>> {
        self.profile_backup.poll()
    }

    fn clear_backup_preview(&mut self) {
        self.profile_backup.clear_preview();
    }
}

impl Requests {
    fn clear_preview(&mut self) {
        self.selected = None;
        self.prepared = None;
        if let Some(job) = self.job.as_mut().filter(|job| job.preview) {
            job.discarded = true;
        }
    }

    fn poll(&mut self) -> Option<Result<Event, Error>> {
        let job = self.job.as_ref()?;
        let outcome = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(job.failure),
        };
        let discarded = job.discarded;
        self.job = None;
        if discarded {
            return Some(Ok(Event::PreviewCleared));
        }
        Some(outcome.map(|outcome| match outcome {
            #[cfg(windows)]
            Outcome::KeyProtection(enabled) => Event::KeyProtection(enabled),
            Outcome::Exported(path) => {
                self.exported = Some(path);
                Event::Exported
            }
            Outcome::Revealed => Event::Revealed,
            Outcome::Picked(path) => {
                let name = path
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned());
                self.selected = path;
                Event::Picked(name)
            }
            Outcome::Inspected(prepared) => {
                let ticket = SessionId::unique();
                let preview = Preview {
                    ticket,
                    name: prepared.name.clone(),
                    room_identity: prepared.room_identity.clone(),
                    contact_identity: prepared.contacts_identity.clone(),
                };
                self.prepared = Some((ticket, Arc::new(prepared)));
                Event::Inspected(preview)
            }
            Outcome::RestoreScheduled => {
                self.restore_scheduled = true;
                self.clear_preview();
                Event::RestoreScheduled
            }
        }))
    }
}

impl Controller {
    pub(super) fn apply_profile_backup(&mut self, command: Command) {
        match command.0 {
            #[cfg(windows)]
            OwnerRequest::KeyProtection {
                requested,
                complete,
            } => {
                use campfire_infrastructure::profile_keys;
                let directory = &self.paths.settings;
                let result = requested
                    .map_or_else(
                        || profile_keys::resume(directory),
                        |enabled| profile_keys::set_enabled(directory, enabled),
                    )
                    .and_then(|()| profile_keys::enabled(directory))
                    .map(Outcome::KeyProtection)
                    .map_err(|error| {
                        eprintln!("key protection: {error:#}");
                        Error::KeyProtection
                    });
                let _ = complete.try_send(result);
            }
            OwnerRequest::Export {
                passphrase,
                complete,
            } => {
                if !passphrase.supports_export() {
                    let _ = complete.try_send(Err(Error::Export));
                    return;
                }
                // The workspace exclusively owns the latest in-memory profile.
                let snapshot = serde_json::to_string(&self.settings).map(Zeroizing::new);
                let paths = self.paths.clone();
                spawn(complete, Error::Export, move || {
                    let snapshot = snapshot?;
                    crate::profile_backup::export(&paths, &snapshot, passphrase.into_secret())
                        .map(Outcome::Exported)
                });
            }
            OwnerRequest::Pick { complete } => {
                let directory = self.paths.root.join("Backups");
                let ui = self.ui.clone();
                let labels = self.copy.dialog_labels();
                spawn(complete, Error::FileAction, move || {
                    Ok(Outcome::Picked(ui.pick_backup(
                        &directory,
                        labels.backup,
                        labels.backup_filter,
                    )))
                });
            }
            OwnerRequest::ScheduleRestore { prepared, complete } => {
                // Recovery must capture the latest committed settings with the old identities.
                let directory = &self.paths.settings;
                let result = profile_settings::persist_preferences(directory, &self.settings)
                    .and_then(|()| profile_import::schedule(directory, &prepared))
                    .map(|_| Outcome::RestoreScheduled)
                    .map_err(|_| Error::Restore);
                let _ = complete.try_send(result);
            }
        }
    }
}

fn spawn(
    complete: Reply,
    failure: Error,
    work: impl FnOnce() -> anyhow::Result<Outcome> + Send + 'static,
) {
    let failed = complete.clone();
    if thread::Builder::new()
        .name("campfire-profile-backup".into())
        .spawn(move || {
            let _ = complete.try_send(work().map_err(|_| failure));
        })
        .is_err()
    {
        let _ = failed.try_send(Err(failure));
    }
}

#[cfg(feature = "test-support")]
pub(in crate::room_workspace) mod tests {
    use super::*;

    pub fn dismissing_settings_invalidates_a_late_file_selection() {
        let (complete, result) = mpsc::sync_channel(1);
        let mut requests = Requests {
            selected: Some(PathBuf::from("old-fixture.age")),
            job: Some(Job {
                result,
                failure: Error::FileAction,
                preview: true,
                discarded: false,
            }),
            ..Requests::default()
        };
        requests.clear_preview();
        assert!(
            complete
                .try_send(Ok(Outcome::Picked(Some(PathBuf::from("new-fixture.age")))))
                .is_ok()
        );
        assert!(matches!(requests.poll(), Some(Ok(Event::PreviewCleared))));
        assert!(requests.selected.is_none());
        assert!(requests.job.is_none());
    }
}
