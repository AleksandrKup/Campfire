use campfire_networking::room::Member;
use campfire_session::notification_sounds::{ActivitySound, voice_activity_sound};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ringtone_starts_and_ends_silently_at_bounded_volume() {
        campfire_audio::test_support::sounds::ringtone_starts_and_ends_silently_at_bounded_volume();
    }

    #[test]
    fn participant_sounds_ignore_speaking_and_batch_roster_changes() {
        let member = |name: &str| {
            let mut member = Member {
                structured_calls: true,
                name: name.into(),
                address: campfire_networking::identity::EndpointAddr::new(
                    campfire_networking::identity::SecretKey::generate().public(),
                ),
                presence: Default::default(),
                contact: None,
            };
            member.presence.voice = true;
            member
        };
        let own = member("own");
        let friend = member("friend");
        let own_id = own.address.id.to_string();
        assert_eq!(
            voice_activity_sound(&[], &[own.clone(), friend.clone()], &own_id),
            None
        );
        assert_eq!(
            voice_activity_sound(
                std::slice::from_ref(&own),
                &[own.clone(), friend.clone()],
                &own_id
            ),
            Some(ActivitySound::Joined)
        );
        let mut speaking = friend.clone();
        speaking.presence.speaking = true;
        speaking.presence.muted = true;
        assert_eq!(
            voice_activity_sound(
                &[own.clone(), friend.clone()],
                &[own.clone(), speaking],
                &own_id
            ),
            None
        );
        assert_eq!(
            voice_activity_sound(&[own.clone(), friend], std::slice::from_ref(&own), &own_id),
            Some(ActivitySound::Left)
        );
        campfire_audio::test_support::sounds::activity_waveforms_are_bounded_and_audible();
    }
}
