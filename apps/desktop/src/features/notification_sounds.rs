use crate::networking::room::Member;
use std::collections::HashSet;

pub use campfire_application::notifications::Sounds as NotificationPreferences;
pub use campfire_audio::sounds::ActivitySound;

pub fn voice_activity_sound(
    previous: &[Member],
    current: &[Member],
    own_id: &str,
) -> Option<ActivitySound> {
    // A first roster is a snapshot, not a burst of individual join events.
    if previous.is_empty() {
        return None;
    }
    let participants = |members: &[Member]| -> HashSet<_> {
        members
            .iter()
            .filter(|member| member.presence.voice && member.address.id.to_string() != own_id)
            .map(|member| member.address.id)
            .collect()
    };
    let previous = participants(previous);
    let current = participants(current);
    if current.difference(&previous).next().is_some() {
        Some(ActivitySound::Joined)
    } else if previous.difference(&current).next().is_some() {
        Some(ActivitySound::Left)
    } else {
        None
    }
}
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
