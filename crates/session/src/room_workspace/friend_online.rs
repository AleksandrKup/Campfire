use campfire_networking::identity::EndpointId;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
const FRIEND_ONLINE_DELAY: Duration = Duration::from_secs(3);
const FRIEND_OFFLINE_GRACE: Duration = Duration::from_secs(60);
const FRIEND_NOTIFICATION_GAP: Duration = Duration::from_secs(5);
const FRIEND_NOTIFICATION_WINDOW: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct FriendNotifications {
    friends: HashMap<EndpointId, FriendPresence>,
    next_poll: Option<Instant>,
    quiet_until: Option<Instant>,
    last_shown: Option<Instant>,
}

#[derive(Default)]
struct FriendPresence {
    online_since: Option<Instant>,
    offline_since: Option<Instant>,
    notified: bool,
}

impl FriendNotifications {
    pub(super) fn begin_poll(&mut self, enabled: bool, now: Instant) -> bool {
        if !enabled {
            if self.next_poll.is_some() {
                *self = Self::default();
            }
            return false;
        }
        if self.next_poll.is_some_and(|next| now < next) {
            return false;
        }
        self.next_poll = Some(now + Duration::from_secs(1));
        self.quiet_until
            .get_or_insert(now + Duration::from_secs(10));
        true
    }

    pub(super) fn retain(&mut self, is_friend: impl Fn(EndpointId) -> bool) {
        self.friends.retain(|id, _| is_friend(*id));
    }

    pub(super) fn observe(
        &mut self,
        id: EndpointId,
        online: bool,
        silent: bool,
        now: Instant,
    ) -> bool {
        if !online {
            if let Some(presence) = self.friends.get_mut(&id) {
                presence.online_since = None;
                let offline_since = *presence.offline_since.get_or_insert(now);
                if now.saturating_duration_since(offline_since) >= FRIEND_OFFLINE_GRACE {
                    self.friends.remove(&id);
                }
            }
            return false;
        }

        let presence = self.friends.entry(id).or_default();
        if presence
            .offline_since
            .take()
            .is_some_and(|since| now.saturating_duration_since(since) >= FRIEND_OFFLINE_GRACE)
        {
            presence.notified = false;
        }
        let online_for = now.saturating_duration_since(*presence.online_since.get_or_insert(now));
        if presence.notified || online_for < FRIEND_ONLINE_DELAY {
            return false;
        }
        if silent
            || self.quiet_until.is_some_and(|until| now < until)
            || online_for >= FRIEND_NOTIFICATION_WINDOW
        {
            presence.notified = true;
            return false;
        }
        if self.last_shown.is_some_and(|previous| {
            now.saturating_duration_since(previous) < FRIEND_NOTIFICATION_GAP
        }) {
            return false;
        }
        presence.notified = true;
        self.last_shown = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friend_notifications_ignore_initial_presence_and_brief_reconnects() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let id = campfire_networking::identity::SecretKey::generate().public();
        let mut notifications = FriendNotifications::default();
        assert!(notifications.begin_poll(true, start));
        assert!(!notifications.observe(id, true, false, start));
        assert!(!notifications.observe(id, true, false, at(3)));
        assert!(!notifications.observe(id, false, false, at(20)));
        assert!(!notifications.observe(id, true, false, at(30)));
        assert!(!notifications.observe(id, true, false, at(33)));
        assert!(!notifications.observe(id, false, false, at(40)));
        assert!(!notifications.observe(id, true, false, at(101)));
        assert!(notifications.observe(id, true, false, at(104)));
        assert!(!notifications.observe(id, true, false, at(110)));
        assert!(!notifications.begin_poll(false, at(111)));
        assert!(notifications.begin_poll(true, at(112)));
        assert!(!notifications.observe(id, true, false, at(112)));
        assert!(!notifications.observe(id, true, false, at(115)));
    }

    #[test]
    fn simultaneous_friends_are_spaced_and_quiet_mode_suppresses_delivery() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut notifications = FriendNotifications::default();
        assert!(notifications.begin_poll(true, start));
        let first = campfire_networking::identity::SecretKey::generate().public();
        let second = campfire_networking::identity::SecretKey::generate().public();
        let quiet = campfire_networking::identity::SecretKey::generate().public();
        for id in [first, second, quiet] {
            assert!(!notifications.observe(id, true, false, at(15)));
        }
        assert!(notifications.observe(first, true, false, at(18)));
        assert!(!notifications.observe(second, true, false, at(18)));
        assert!(!notifications.observe(quiet, true, true, at(18)));
        assert!(notifications.observe(second, true, false, at(23)));
        assert!(!notifications.observe(quiet, true, false, at(28)));
    }
}
