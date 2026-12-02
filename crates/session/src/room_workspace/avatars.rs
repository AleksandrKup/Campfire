use super::{Command, Session};
use crate::profile_settings::Settings;
use campfire_application::{
    profile::Avatar,
    session::{CommandSink, QueueUnavailable},
};
use campfire_infrastructure::profile_avatar::{AvatarDigest, ProfileAvatar};
use campfire_networking::identity::EndpointId;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
const QUEUE_RETRY: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct RemoteAvatars {
    members: HashMap<EndpointId, MemberAvatar>,
    next_request: Option<Instant>,
}

struct MemberAvatar {
    digest: AvatarDigest,
    image: Option<Avatar>,
    request_at: Instant,
}

impl Session {
    pub(super) fn flush_avatars(&mut self, settings: &Settings) {
        if self.room.is_none() {
            return;
        }
        let commands = self.connection.commands();
        if self.publish_avatar
            && commands
                .try_send_with(&mut || Command::SetAvatar(settings.avatar.clone()))
                .is_ok()
        {
            self.publish_avatar = false;
        }
        self.avatars.request_due(commands, Instant::now());
    }
}

impl RemoteAvatars {
    pub(super) fn restore(&mut self, peer: EndpointId, avatar: &ProfileAvatar) {
        let current = self.members.entry(peer).or_insert(MemberAvatar {
            digest: avatar.digest(),
            image: None,
            request_at: Instant::now(),
        });
        if current.digest == avatar.digest() && current.image.is_none() {
            current.image = avatar.display_avatar();
        }
    }

    pub(super) fn update(
        &mut self,
        advertised: impl Iterator<Item = (EndpointId, AvatarDigest)>,
        now: Instant,
    ) {
        // Keep one image per currently authenticated member and advertised digest.
        let old = &mut self.members;
        self.members = advertised
            .map(|(peer, digest)| {
                let avatar = old
                    .remove(&peer)
                    .filter(|avatar| avatar.digest == digest)
                    .unwrap_or(MemberAvatar {
                        digest,
                        image: None,
                        request_at: now,
                    });
                (peer, avatar)
            })
            .collect();
        self.next_request = self.pending_request();
    }

    /// Contact presence carries a digest only for an authenticated profile announcement.
    pub(super) fn observe_friend(
        &mut self,
        peer: EndpointId,
        digest: Option<AvatarDigest>,
        commands: &dyn CommandSink<campfire_networking::contacts::Command>,
    ) -> bool {
        let Some(digest) = digest else {
            return self
                .members
                .remove(&peer)
                .is_some_and(|old| old.image.is_some());
        };
        let now = Instant::now();
        let entry = self.members.entry(peer).or_insert(MemberAvatar {
            digest,
            image: None,
            request_at: now,
        });
        let removed = entry.digest != digest && entry.image.take().is_some();
        if entry.digest != digest {
            entry.digest = digest;
            entry.request_at = now;
        }
        if entry.image.is_none()
            && entry.request_at <= now
            && commands
                .try_send_with(
                    &mut || campfire_networking::contacts::Command::FetchAvatar {
                        id: peer.to_string(),
                        digest,
                    },
                )
                .is_ok()
        {
            entry.request_at = now + RESPONSE_TIMEOUT;
        }
        removed
    }

    pub(super) fn remove(&mut self, peer: EndpointId) {
        self.members.remove(&peer);
    }

    pub(super) fn get(&self, peer: EndpointId) -> Option<&Avatar> {
        self.members.get(&peer)?.image.as_ref()
    }

    pub(super) fn receive(&mut self, peer: &str, avatar: ProfileAvatar) -> bool {
        let Ok(peer) = peer.parse::<EndpointId>() else {
            return false;
        };
        let Some(current) = self.members.get_mut(&peer) else {
            return false;
        };
        if current.digest != avatar.digest() || current.image.is_some() {
            return false;
        }
        current.image = avatar.display_avatar();
        current.image.is_some()
    }

    fn request_due(&mut self, commands: &dyn CommandSink<Command>, now: Instant) {
        if self.next_request.is_none_or(|deadline| deadline > now) {
            return;
        }
        for (peer, avatar) in &mut self.members {
            if avatar.image.is_some() || avatar.request_at > now {
                continue;
            }
            match commands.try_send_with(&mut || Command::FetchAvatar {
                peer: peer.to_string(),
                digest: avatar.digest,
            }) {
                Ok(()) => avatar.request_at = now + RESPONSE_TIMEOUT,
                Err(QueueUnavailable::Full) => {
                    self.next_request = Some(now + QUEUE_RETRY);
                    return;
                }
                Err(QueueUnavailable::Closed) => {
                    self.next_request = None;
                    return;
                }
            }
        }
        self.next_request = self.pending_request();
    }

    fn pending_request(&self) -> Option<Instant> {
        self.members
            .values()
            .filter_map(|avatar| avatar.image.is_none().then_some(avatar.request_at))
            .min()
    }
}

#[cfg(feature = "test-support")]
pub(in crate::room_workspace) mod tests {
    use super::*;

    pub fn changed_or_departed_members_discard_stale_images() {
        let peer = campfire_networking::identity::SecretKey::generate().public();
        let peer_name = peer.to_string();
        let original = ProfileAvatar::solid_for_test([30, 60, 90, 255]);
        let changed = ProfileAvatar::solid_for_test([90, 60, 30, 255]);
        let mut cached = RemoteAvatars::default();
        let now = Instant::now();

        cached.update([(peer, original.digest())].into_iter(), now);
        assert!(cached.receive(&peer_name, original.clone()));
        let first_pixels = cached.get(peer).unwrap().rgba.clone();
        assert_eq!(&first_pixels[..4], &[30, 60, 90, 255]);
        cached.update([(peer, original.digest())].into_iter(), now);
        assert!(std::sync::Arc::ptr_eq(
            &first_pixels,
            &cached.get(peer).unwrap().rgba,
        ));

        cached.update([(peer, changed.digest())].into_iter(), now);
        assert!(cached.get(peer).is_none());
        assert!(!cached.receive(&peer_name, original));
        assert!(cached.receive(&peer_name, changed.clone()));
        assert!(!cached.receive(&peer_name, changed.clone()));
        let current_pixels = &cached.get(peer).unwrap().rgba;
        assert_eq!(&current_pixels[..4], &[90, 60, 30, 255]);

        cached.update([].into_iter(), now);
        assert!(cached.get(peer).is_none());
        assert!(!cached.receive(&peer_name, changed));
    }

    pub fn pending_avatar_request_retries_after_full_queue_and_waits_for_response() {
        let peer = campfire_networking::identity::SecretKey::generate().public();
        let digest = [13; 32];
        let now = Instant::now();
        let mut cached = RemoteAvatars::default();
        cached.update([(peer, digest)].into_iter(), now);

        let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
        assert!(sender.try_send(Command::NetworkChanged).is_ok());
        let queue = campfire_networking::session::Queue(&sender);
        cached.request_due(&queue, now);
        assert!(matches!(receiver.try_recv(), Ok(Command::NetworkChanged)));
        cached.request_due(&queue, now);
        assert!(receiver.try_recv().is_err());

        let first_request = now + QUEUE_RETRY;
        cached.request_due(&queue, first_request);
        assert!(
            matches!(receiver.try_recv(), Ok(Command::FetchAvatar { peer: name, digest: sent }) if name == peer.to_string() && sent == digest)
        );
        cached.request_due(&queue, first_request);
        assert!(receiver.try_recv().is_err());
        cached.request_due(&queue, first_request + RESPONSE_TIMEOUT);
        assert!(matches!(
            receiver.try_recv(),
            Ok(Command::FetchAvatar { .. })
        ));
    }
}
