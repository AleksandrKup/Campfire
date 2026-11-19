use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum RoomFilter {
    #[default]
    All,
    Favorites,
}
pub struct RoomSummary<'a> {
    pub index: usize,
    pub id: &'a str,
    pub name: &'a str,
}

pub fn visible_rooms<'a>(
    rooms: impl Iterator<Item = RoomSummary<'a>>,
    favorites: &HashSet<String>,
    query: &str,
    filter: RoomFilter,
) -> Vec<RoomSummary<'a>> {
    let query = query.trim().to_lowercase();
    let mut rooms: Vec<_> = rooms
        .filter(|room| {
            (filter == RoomFilter::All || favorites.contains(room.id))
                && room.name.to_lowercase().contains(&query)
        })
        .collect();
    rooms.sort_by_cached_key(|room| {
        (
            !favorites.contains(room.id),
            room.name.to_lowercase(),
            room.id,
        )
    });
    rooms
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sorting_and_filtering_keep_original_room_indices_and_stable_favorites() {
        let favorites = HashSet::from(["beta".into(), "gamma".into()]);
        let rooms = [("beta", "Бета"), ("alpha", "Альфа"), ("gamma", "Гамма")];
        let summaries = || {
            rooms
                .iter()
                .enumerate()
                .map(|(index, (id, name))| RoomSummary { index, id, name })
        };
        assert_eq!(
            visible_rooms(summaries(), &favorites, "", RoomFilter::All)
                .iter()
                .map(|room| room.index)
                .collect::<Vec<_>>(),
            vec![0, 2, 1]
        );
        assert_eq!(
            visible_rooms(summaries(), &favorites, " ГА ", RoomFilter::Favorites)[0].index,
            2
        );
        let renamed = [RoomSummary {
            index: 7,
            id: "beta",
            name: "Новое имя",
        }];
        assert_eq!(
            visible_rooms(renamed.into_iter(), &favorites, "", RoomFilter::Favorites)[0].index,
            7
        );
    }
}
