//! Keep immutable lookup and display order together with the room snapshot.
use super::RoomParticipant;
use std::{collections::HashMap, ops::Deref};

#[derive(Default)]
pub(super) struct Roster {
    people: Vec<RoomParticipant>,
    by_peer: HashMap<String, usize>,
    by_name: Vec<usize>,
}

impl Deref for Roster {
    type Target = [RoomParticipant];

    fn deref(&self) -> &Self::Target {
        &self.people
    }
}

impl Roster {
    /// Returns true only if cached names, identities or mention targets changed.
    pub(super) fn replace(&mut self, people: Vec<RoomParticipant>) -> bool {
        let changed = self.people.len() != people.len()
            || self.people.iter().zip(&people).any(|(before, after)| {
                before.id != after.id || before.name != after.name || before.local != after.local
            });
        if changed {
            self.by_peer = people
                .iter()
                .enumerate()
                .map(|(index, person)| (person.id.clone(), index))
                .collect();
            self.by_name = (0..people.len()).collect();
            self.by_name.sort_by_cached_key(|&index| {
                let person = &people[index];
                (person.name.to_lowercase(), person.id.as_str())
            });
        }
        self.people = people;
        changed
    }

    pub(super) fn find(&self, peer: &str) -> Option<&RoomParticipant> {
        self.by_peer.get(peer).map(|&index| &self.people[index])
    }

    pub(super) fn by_name(&self) -> impl Iterator<Item = &RoomParticipant> + Clone {
        self.by_name.iter().map(|&index| &self.people[index])
    }

    pub(super) fn activity_for(&mut self, peer: &str) -> Option<&mut RoomParticipant> {
        let &index = self.by_peer.get(peer)?;
        self.people.get_mut(index)
    }

    /// The voice controls only update gain and activity. Identity changes
    /// always arrive as a new snapshot through replace().
    pub(super) fn for_voice_update(&mut self) -> &mut [RoomParticipant] {
        &mut self.people
    }
}
