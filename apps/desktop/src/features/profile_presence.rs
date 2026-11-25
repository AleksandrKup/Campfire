pub(crate) use campfire_application::profile::status::ProfilePresence;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::tr;
    use campfire_application::profile::status::Mode as PresenceMode;
    #[test]
    fn invisible_does_not_publish_custom_status_in_a_shared_room_and_dnd_silences_ringing() {
        let presence = ProfilePresence {
            mode: PresenceMode::Invisible,
            status: tr!(custom_status_2).into(),
            activity: Some("Synthetic game".into()),
        };
        assert!(!presence.visible_to_friends(true));
        assert!(presence.for_contacts().status.is_empty());
        assert!(presence.for_contacts().activity.is_none());
        assert_eq!(presence.in_shared_room(), ProfilePresence::default());
        assert!(PresenceMode::Invisible.allows_ringtone());
        assert!(!PresenceMode::DoNotDisturb.allows_ringtone());
        assert!(!ProfilePresence::default().visible_to_friends(false));
    }

    #[test]
    fn status_is_bounded_by_characters_and_unknown_modes_are_hidden() {
        let presence = ProfilePresence {
            mode: PresenceMode::Away,
            status: format!("\n{}\0", "🔥".repeat(200)),
            activity: None,
        };
        assert_eq!(presence.normalized().status.chars().count(), 128);
        let restored: ProfilePresence =
            serde_json::from_str(r#"{"mode":"future-private-mode","status":"test"}"#).unwrap();
        assert_eq!(restored.mode, PresenceMode::Invisible);
        assert_eq!(
            serde_json::from_str::<ProfilePresence>("{}").unwrap(),
            ProfilePresence::default()
        );
    }
}
