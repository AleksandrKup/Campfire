//! Background persistence of the last authenticated avatar of each friend.

use super::{MAX_PNG_BYTES, ProfileAvatar};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, mpsc},
    thread::{self, JoinHandle},
};

type Restored = Vec<(String, ProfileAvatar)>;

#[derive(Default)]
struct Pending {
    // Coalesce repeated changes: disk speed cannot grow a queue of PNG copies.
    writes: HashMap<String, Option<ProfileAvatar>>,
    stopping: bool,
}

pub struct Store {
    pending: Arc<(Mutex<Pending>, Condvar)>,
    restored: mpsc::Receiver<Restored>,
    worker: Option<JoinHandle<()>>,
}

impl Store {
    pub fn open(settings: &Path, friends: impl Iterator<Item = String>) -> Self {
        let directory = settings.join("FriendAvatars");
        let friends: Vec<_> = friends.filter(|id| valid_id(id)).collect();
        let pending = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let worker_pending = pending.clone();
        let (sender, restored) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("campfire-friend-avatars".into())
            .spawn(move || {
                let images = friends
                    .into_iter()
                    .filter_map(|id| load(&directory, &id).map(|avatar| (id, avatar)))
                    .collect();
                let _ = sender.send(images);
                loop {
                    let (lock, ready) = &*worker_pending;
                    let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
                    while state.writes.is_empty() && !state.stopping {
                        state = ready.wait(state).unwrap_or_else(|error| error.into_inner());
                    }
                    if state.writes.is_empty() && state.stopping {
                        break;
                    }
                    let writes = std::mem::take(&mut state.writes);
                    drop(state);
                    for (id, avatar) in writes {
                        if let Err(error) = save(&directory, &id, avatar.as_ref()) {
                            eprintln!("friend avatar cache: {error:#}");
                        }
                    }
                }
            })
            .inspect_err(|error| eprintln!("friend avatar cache worker: {error}"))
            .ok();
        Self {
            pending,
            restored,
            worker,
        }
    }

    pub fn poll_restored(&self) -> Option<Restored> {
        self.restored.try_recv().ok()
    }

    pub fn persist(&self, id: &str, avatar: Option<ProfileAvatar>) {
        if self.worker.is_none() || !valid_id(id) {
            return;
        }
        let (lock, ready) = &*self.pending;
        let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
        state.writes.insert(id.to_owned(), avatar);
        ready.notify_one();
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let (lock, ready) = &*self.pending;
        lock.lock()
            .unwrap_or_else(|error| error.into_inner())
            .stopping = true;
        ready.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn check_directory(directory: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(directory)?;
    if !metadata.is_dir() || crate::platform_files::is_redirected(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid avatar cache directory",
        ));
    }
    Ok(())
}

fn avatar_path(directory: &Path, id: &str) -> PathBuf {
    directory.join(format!("{id}.png"))
}

fn load(directory: &Path, id: &str) -> Option<ProfileAvatar> {
    check_directory(directory).ok()?;
    let path = avatar_path(directory, id);
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || crate::platform_files::is_redirected(&metadata) {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_PNG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    ProfileAvatar::from_png(bytes).ok()
}

fn save(directory: &Path, id: &str, avatar: Option<&ProfileAvatar>) -> anyhow::Result<()> {
    let path = avatar_path(directory, id);
    if let Some(avatar) = avatar {
        match fs::create_dir(directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        check_directory(directory)?;
        crate::storage::write_atomically(&path, avatar.png())?;
    } else if let Err(error) = check_directory(directory).and_then(|()| fs::remove_file(path))
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    Ok(())
}
