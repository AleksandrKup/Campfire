use super::{AvatarCache, CachedAvatar};
use crate::profile_avatar::{AvatarDigest, MAX_PNG_BYTES, ProfileAvatar};
use iroh::EndpointId;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read},
    path::Path,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::Instant,
};

type RestoredAvatars = Vec<(String, ProfileAvatar)>;

pub(in crate::app) struct FriendAvatars {
    pub(in crate::app) images: AvatarCache,
    restoring: HashSet<String>,
    restored: Receiver<RestoredAvatars>,
    writes: Option<Sender<(EndpointId, Option<ProfileAvatar>)>>,
    worker: Option<JoinHandle<()>>,
}

impl FriendAvatars {
    pub(in crate::app) fn open(settings: &Path, friends: impl Iterator<Item = EndpointId>) -> Self {
        let friends: Vec<_> = friends.collect();
        let restoring = friends.iter().map(ToString::to_string).collect();
        let directory = settings.join("FriendAvatars");
        let (restored_sender, restored) = mpsc::channel();
        let (writer, writes) = mpsc::channel::<(EndpointId, Option<ProfileAvatar>)>();
        let worker = thread::Builder::new()
            .name("campfire-friend-avatars".into())
            .spawn(move || {
                let images = friends
                    .into_iter()
                    .filter_map(|id| load(&directory, id).map(|avatar| (id.to_string(), avatar)))
                    .collect();
                let _ = restored_sender.send(images);
                for (id, avatar) in writes {
                    if let Err(error) = save(&directory, id, avatar.as_ref()) {
                        eprintln!("friend avatar cache: {error:#}");
                    }
                }
            });
        Self {
            images: AvatarCache::default(),
            restoring,
            restored,
            writes: Some(writer),
            worker: worker.ok(),
        }
    }

    pub(in crate::app) fn poll_restored(&mut self) {
        match self.restored.try_recv() {
            Ok(images) => {
                let mut entries = self.images.entries();
                for (id, image) in images {
                    if !self.restoring.contains(&id) {
                        continue;
                    }
                    let cached = entries.entry(id).or_insert_with(|| CachedAvatar {
                        digest: image.digest(),
                        retry_at: Instant::now(),
                        image: None,
                        texture: Default::default(),
                    });
                    if cached.image.is_none() {
                        cached.image = Some(image);
                    }
                }
                self.restoring.clear();
            }
            Err(mpsc::TryRecvError::Disconnected) => self.restoring.clear(),
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    pub(in crate::app) fn observe(
        &mut self,
        id: &str,
        digest: Option<AvatarDigest>,
        request: impl FnOnce(AvatarDigest) -> bool,
    ) {
        if digest.is_some() {
            self.images.observe_digest(id, digest, true, request);
        } else {
            let recovering = self.restoring.remove(id);
            if self.images.remove(id) || recovering {
                self.persist(id, None);
            }
        }
    }

    pub(in crate::app) fn receive(&mut self, id: &str, avatar: ProfileAvatar) {
        if self.images.receive(id, avatar.clone()) {
            self.restoring.remove(id);
            self.persist(id, Some(avatar));
        }
    }

    pub(in crate::app) fn remove(&mut self, id: &str) {
        self.restoring.remove(id);
        self.images.remove(id);
        self.persist(id, None);
    }

    fn persist(&self, id: &str, avatar: Option<ProfileAvatar>) {
        if let Some(writer) = &self.writes
            && let Ok(id) = id.parse()
        {
            let _ = writer.send((id, avatar));
        }
    }
}

impl Drop for FriendAvatars {
    fn drop(&mut self) {
        self.writes.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn check_directory(directory: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(directory)?;
    if !metadata.is_dir() || campfire_infrastructure::platform_files::is_redirected(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Некорректная папка кэша аватарок",
        ));
    }
    Ok(())
}

fn load(directory: &Path, id: EndpointId) -> Option<ProfileAvatar> {
    check_directory(directory).ok()?;
    let path = directory.join(format!("{id}.png"));
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || campfire_infrastructure::platform_files::is_redirected(&metadata) {
        return None;
    }
    let mut png = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_PNG_BYTES as u64 + 1)
        .read_to_end(&mut png)
        .ok()?;
    ProfileAvatar::from_png(png).ok()
}

fn save(directory: &Path, id: EndpointId, avatar: Option<&ProfileAvatar>) -> anyhow::Result<()> {
    let path = directory.join(format!("{id}.png"));
    if let Some(avatar) = avatar {
        match fs::create_dir(directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        check_directory(directory)?;
        crate::storage::write_atomically(&path, avatar.png())?;
    } else {
        let removed = check_directory(directory).and_then(|()| fs::remove_file(path));
        if let Err(error) = removed
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn fixture_directory() -> std::path::PathBuf {
        let directory = crate::storage::test_fixture_root()
            .join(format!("friend-avatars-{}", rand::random::<u64>()));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn finish_restore(cache: &mut FriendAvatars) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cache.restoring.is_empty() {
            assert!(
                Instant::now() < deadline,
                "avatar cache worker did not finish"
            );
            cache.poll_restored();
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn displayed(cache: &FriendAvatars, id: &str) -> Option<ProfileAvatar> {
        cache
            .images
            .entries()
            .get(id)
            .and_then(|entry| entry.image.clone())
    }

    #[test]
    fn friend_avatar_survives_restart_and_updates_only_after_receiving_the_new_image() {
        let directory = fixture_directory();
        let id = iroh::SecretKey::generate().public();
        let contact = id.to_string();
        let old = ProfileAvatar::solid_for_test([60, 80, 120, 255]);
        let new = ProfileAvatar::solid_for_test([90, 20, 60, 255]);
        let mut first = FriendAvatars::open(&directory, [id].into_iter());
        first.observe(&contact, Some(old.digest()), |_| true);
        first.receive(&contact, old.clone());
        drop(first);

        let mut reopened = FriendAvatars::open(&directory, [id].into_iter());
        finish_restore(&mut reopened);
        assert_eq!(displayed(&reopened, &contact), Some(old.clone()));
        reopened.observe(&contact, Some(old.digest()), |_| panic!("already cached"));
        reopened.observe(&contact, Some(new.digest()), |digest| {
            assert_eq!(digest, new.digest());
            true
        });
        reopened.receive(&contact, old.clone());
        assert_eq!(displayed(&reopened, &contact), Some(old));
        reopened.receive(&contact, new.clone());
        assert_eq!(displayed(&reopened, &contact), Some(new.clone()));
        drop(reopened);
        let mut reopened = FriendAvatars::open(&directory, [id].into_iter());
        finish_restore(&mut reopened);
        assert_eq!(displayed(&reopened, &contact), Some(new));
    }

    #[test]
    fn avatar_removal_wins_against_queued_restore_and_corrupt_files_are_ignored() {
        let directory = fixture_directory();
        let avatars = directory.join("FriendAvatars");
        let id = iroh::SecretKey::generate().public();
        let other = iroh::SecretKey::generate().public();
        let contact = id.to_string();
        let image = ProfileAvatar::solid_for_test([255, 40, 20, 255]);
        save(&avatars, id, Some(&image)).unwrap();
        fs::write(avatars.join(format!("{other}.png")), b"not a PNG").unwrap();
        let mut cache = FriendAvatars::open(&directory, [id, other].into_iter());
        cache.observe(&contact, None, |_| {
            panic!("removed avatars cannot be fetched")
        });
        finish_restore(&mut cache);
        assert_eq!(displayed(&cache, &contact), None);
        assert_eq!(displayed(&cache, &other.to_string()), None);
        cache.remove(&other.to_string());
        drop(cache);
        assert!(!avatars.join(format!("{id}.png")).exists());
        assert!(!avatars.join(format!("{other}.png")).exists());
    }
}
