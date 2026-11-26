use campfire_networking::room::Member;
use std::collections::HashSet;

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
