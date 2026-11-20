use crate::profile_presence::ProfilePresence;

#[derive(Clone, Copy)]
pub(super) enum ObservationSource {
    IncomingRequest,
    ProbeReply,
}

#[derive(Default)]
pub(super) struct ObservedPresence {
    pub(super) profile: ProfilePresence,
    confirmed_by_probe: bool,
}

impl ObservedPresence {
    pub(super) fn observe(&mut self, profile: ProfilePresence, source: ObservationSource) -> bool {
        // Incoming requests can have been delayed before the sender changed status.
        // Once a direct probe confirmed a status, only subsequent probe replies update it.
        let confirmed = matches!(source, ObservationSource::ProbeReply);
        if self.confirmed_by_probe && !confirmed {
            return false;
        }
        let profile = profile.for_contacts();
        let changed = self.profile != profile;
        self.profile = profile;
        self.confirmed_by_probe |= confirmed;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile_presence::PresenceMode;
    #[test]
    fn a_delayed_incoming_ping_cannot_restore_online_after_a_confirmed_invisible_status() {
        let mut observed = ObservedPresence::default();
        let hidden = ProfilePresence {
            mode: PresenceMode::Invisible,
            status: "Не передавать".into(),
            activity: Some("Synthetic game".into()),
        };
        observed.observe(hidden.clone(), ObservationSource::IncomingRequest);
        assert!(!observed.profile.visible_to_friends(true));
        observed.observe(hidden, ObservationSource::ProbeReply);
        observed.observe(
            ProfilePresence::default(),
            ObservationSource::IncomingRequest,
        );
        assert!(!observed.profile.visible_to_friends(true));
        assert!(observed.profile.status.is_empty());
        assert!(observed.observe(ProfilePresence::default(), ObservationSource::ProbeReply));
        assert!(observed.profile.visible_to_friends(true));
    }
}
