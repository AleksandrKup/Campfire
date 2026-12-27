use crate::profile_presence::ProfilePresence;
use std::time::Instant;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PresenceChange {
    StaleProbe,
    Unchanged,
    Changed,
}

#[derive(Default)]
pub(super) struct ObservedPresence {
    pub(super) profile: ProfilePresence,
    last_probe: Option<Instant>,
}

impl ObservedPresence {
    // The room intentionally carries a neutral profile for invisible friends.
    // Losing contact is not evidence that they changed their visibility.
    pub(super) fn expire(&mut self, now: Instant) -> ProfilePresence {
        if self.profile.mode == campfire_application::profile::status::Mode::Invisible {
            self.last_probe = Some(now);
        } else {
            *self = Self::default();
        }
        self.profile.clone()
    }

    pub(super) fn observe(
        &mut self,
        profile: ProfilePresence,
        probe_started_at: Option<Instant>,
    ) -> PresenceChange {
        if let Some(previous) = self.last_probe {
            match probe_started_at {
                None => return PresenceChange::Unchanged,
                Some(started) if started <= previous => return PresenceChange::StaleProbe,
                _ => {}
            }
        }
        let profile = profile.for_contacts();
        let changed = self.profile != profile;
        self.profile = profile;
        self.last_probe = probe_started_at;
        if changed {
            PresenceChange::Changed
        } else {
            PresenceChange::Unchanged
        }
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    use crate::profile_presence::PresenceMode;

    pub(crate) fn a_delayed_incoming_ping_cannot_restore_online_after_a_confirmed_invisible_status()
    {
        let mut observed = ObservedPresence::default();
        let first = Instant::now();
        let second = first + std::time::Duration::from_millis(1);
        let hidden = ProfilePresence {
            mode: PresenceMode::Invisible,
            status: "Не передавать".into(),
            activity: Some("Synthetic game".into()),
        };
        observed.observe(hidden.clone(), None);
        assert!(!observed.profile.visible_to_friends(true));
        assert_eq!(
            observed.observe(hidden, Some(second)),
            PresenceChange::Unchanged
        );
        assert_eq!(
            observed.observe(ProfilePresence::default(), Some(first)),
            PresenceChange::StaleProbe
        );
        observed.observe(ProfilePresence::default(), None);
        assert!(!observed.profile.visible_to_friends(true));
        assert!(observed.profile.status.is_empty());
        let expired = observed.expire(second);
        assert_eq!(expired.mode, PresenceMode::Invisible);
        assert!(expired.status.is_empty() && expired.activity.is_none());
        observed.observe(ProfilePresence::default(), None);
        assert!(!observed.profile.visible_to_friends(true));
        assert_eq!(
            observed.observe(ProfilePresence::default(), Some(first)),
            PresenceChange::StaleProbe
        );
        assert_eq!(
            observed.observe(
                ProfilePresence::default(),
                Some(second + std::time::Duration::from_millis(1))
            ),
            PresenceChange::Changed
        );
        assert!(observed.profile.visible_to_friends(true));
        observed.profile.status = "Synthetic status".into();
        assert_eq!(observed.expire(second), ProfilePresence::default());
    }
}
