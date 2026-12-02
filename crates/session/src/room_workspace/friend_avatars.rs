use super::{Controller, avatars::RemoteAvatars};
use campfire_application::{profile::Avatar, session::CommandSink};
use campfire_infrastructure::profile_avatar::{AvatarDigest, ProfileAvatar, cache::Store};
use campfire_networking::{contacts, identity::EndpointId};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub(super) struct FriendAvatars {
    remote: RemoteAvatars,
    known: HashMap<EndpointId, (AvatarDigest, Avatar)>,
    changed_since_open: HashSet<EndpointId>,
    restoring: bool,
    store: Store,
}

impl FriendAvatars {
    pub(super) fn open(settings: &Path, friends: impl Iterator<Item = EndpointId>) -> Self {
        Self {
            remote: RemoteAvatars::default(),
            known: HashMap::new(),
            changed_since_open: HashSet::new(),
            restoring: true,
            store: Store::open(settings, friends.map(|id| id.to_string())),
        }
    }

    pub(super) fn poll_restored(&mut self) -> bool {
        let Some(restored) = self.store.poll_restored() else {
            return false;
        };
        let mut changed = false;
        for (id, avatar) in restored {
            let Ok(id) = id.parse::<EndpointId>() else {
                continue;
            };
            if !self.changed_since_open.contains(&id) {
                changed |= self.remember_image(id, &avatar);
            }
        }
        self.changed_since_open.clear();
        self.restoring = false;
        changed
    }

    pub(super) fn get(&self, id: EndpointId) -> Option<&Avatar> {
        self.known
            .get(&id)
            .map(|(_, image)| image)
            .or_else(|| self.remote.get(id))
    }

    pub(super) fn observe_friend(
        &mut self,
        id: EndpointId,
        digest: Option<AvatarDigest>,
        commands: &dyn CommandSink<contacts::Command>,
    ) -> bool {
        if digest.is_none() {
            let changed = self.get(id).is_some();
            self.remove(id);
            return changed;
        }
        self.remote.observe_friend(id, digest, commands);
        // Keep the previous authenticated picture until its replacement arrives.
        false
    }

    pub(super) fn receive(&mut self, peer: &str, avatar: ProfileAvatar) -> bool {
        if !self.remote.receive(peer, avatar.clone()) {
            return false;
        }
        let Ok(id) = peer.parse() else { return false };
        self.remember(id, avatar);
        true
    }

    pub(super) fn remember(&mut self, id: EndpointId, avatar: ProfileAvatar) {
        if self.restoring {
            self.changed_since_open.insert(id);
        }
        if self.remember_image(id, &avatar) {
            self.store.persist(&id.to_string(), Some(avatar));
        }
    }

    fn remember_image(&mut self, id: EndpointId, avatar: &ProfileAvatar) -> bool {
        self.remote.restore(id, avatar);
        if self
            .known
            .get(&id)
            .is_some_and(|(digest, _)| *digest == avatar.digest())
        {
            return false;
        }
        let Some(image) = avatar.display_avatar() else {
            return false;
        };
        self.known.insert(id, (avatar.digest(), image));
        true
    }

    pub(super) fn remove(&mut self, id: EndpointId) {
        self.remote.remove(id);
        self.known.remove(&id);
        if self.restoring {
            self.changed_since_open.insert(id);
        }
        self.store.persist(&id.to_string(), None);
    }
}

#[cfg(feature = "test-support")]
pub(in crate::room_workspace) mod tests {
    use super::*;
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };

    fn finish_restore(cache: &mut FriendAvatars) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while cache.restoring {
            assert!(Instant::now() < deadline, "avatar restore did not complete");
            cache.poll_restored();
            thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn friend_avatar_restores_legacy_png_and_survives_restart_and_replacement() {
        let settings = campfire_infrastructure::storage::test_fixture_root().join(format!(
            "friend-avatar-restart-{}",
            campfire_infrastructure::random_id()
        ));
        let directory = settings.join("FriendAvatars");
        fs::create_dir_all(&directory).unwrap();
        let id = campfire_networking::identity::SecretKey::generate().public();
        let peer = id.to_string();
        let original = ProfileAvatar::solid_for_test([30, 60, 90, 255]);
        let replacement = ProfileAvatar::solid_for_test([90, 60, 30, 255]);
        let path = directory.join(format!("{id}.png"));
        // Existing 0.1.30 data is a plain validated PNG under the contact ID.
        fs::write(&path, original.png()).unwrap();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(8);
        let commands = campfire_networking::session::Queue(&sender);
        let mut cache = FriendAvatars::open(&settings, [id].into_iter());
        finish_restore(&mut cache);
        assert_eq!(&cache.get(id).unwrap().rgba[..4], &[30, 60, 90, 255]);
        cache.observe_friend(id, Some(original.digest()), &commands);
        assert!(
            receiver.try_recv().is_err(),
            "cached image was fetched again"
        );
        // A changed announcement must keep the previous image until delivery.
        assert!(!cache.observe_friend(id, Some(replacement.digest()), &commands));
        assert!(matches!(
            receiver.try_recv(),
            Ok(contacts::Command::FetchAvatar { .. })
        ));
        assert_eq!(&cache.get(id).unwrap().rgba[..4], &[30, 60, 90, 255]);
        assert!(!cache.receive(&peer, original));
        assert!(cache.receive(&peer, replacement.clone()));
        assert_eq!(&cache.get(id).unwrap().rgba[..4], &[90, 60, 30, 255]);
        // Going offline does not announce a removal or discard the last image.
        drop(cache);
        assert_eq!(fs::read(&path).unwrap(), replacement.png());
        let mut reopened = FriendAvatars::open(&settings, [id].into_iter());
        finish_restore(&mut reopened);
        assert_eq!(&reopened.get(id).unwrap().rgba[..4], &[90, 60, 30, 255]);
        assert!(!reopened.observe_friend(id, Some(replacement.digest()), &commands));
        assert!(receiver.try_recv().is_err());
        // A fresh authenticated room image takes precedence over the old
        // contact announcement while its next presence update is in flight.
        let room_image = ProfileAvatar::solid_for_test([110, 80, 50, 255]);
        reopened.remember(id, room_image.clone());
        assert_eq!(&reopened.get(id).unwrap().rgba[..4], &[110, 80, 50, 255]);
        drop(reopened);
        assert_eq!(fs::read(&path).unwrap(), room_image.png());
    }

    pub fn friend_avatar_removal_and_new_delivery_win_over_pending_restore() {
        let settings = campfire_infrastructure::storage::test_fixture_root().join(format!(
            "friend-avatar-race-{}",
            campfire_infrastructure::random_id()
        ));
        let directory = settings.join("FriendAvatars");
        fs::create_dir_all(&directory).unwrap();
        let ids: Vec<_> = (0..5)
            .map(|_| campfire_networking::identity::SecretKey::generate().public())
            .collect();
        let original = ProfileAvatar::solid_for_test([20, 40, 60, 255]);
        let replacement = ProfileAvatar::solid_for_test([60, 40, 20, 255]);
        for id in &ids[..3] {
            fs::write(directory.join(format!("{id}.png")), original.png()).unwrap();
        }
        fs::write(directory.join(format!("{}.png", ids[3])), b"invalid PNG").unwrap();
        fs::write(
            directory.join(format!("{}.png", ids[4])),
            vec![0; 41 * 1024],
        )
        .unwrap();
        let (sender, _) = tokio::sync::mpsc::channel(8);
        let commands = campfire_networking::session::Queue(&sender);
        let mut cache = FriendAvatars::open(&settings, ids.iter().copied());
        // Authenticated removal, friend deletion, and room delivery all race restore.
        cache.observe_friend(ids[0], None, &commands);
        cache.remove(ids[1]);
        cache.remember(ids[2], replacement.clone());
        finish_restore(&mut cache);
        assert!(cache.get(ids[0]).is_none());
        assert!(cache.get(ids[1]).is_none());
        assert_eq!(&cache.get(ids[2]).unwrap().rgba[..4], &[60, 40, 20, 255]);
        assert!(cache.get(ids[3]).is_none());
        assert!(cache.get(ids[4]).is_none());
        drop(cache);
        assert!(!directory.join(format!("{}.png", ids[0])).exists());
        assert!(!directory.join(format!("{}.png", ids[1])).exists());
        assert_eq!(
            fs::read(directory.join(format!("{}.png", ids[2]))).unwrap(),
            replacement.png()
        );
    }
}

impl Controller {
    pub(super) fn poll_friend_avatars(&mut self) {
        if self.friend_avatars.poll_restored() {
            self.send_contacts_snapshot();
            self.send_room_participants();
        }
    }
}
