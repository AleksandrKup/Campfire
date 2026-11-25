use crate::localization::tr;
use crate::{
    chat::{ChatMessage, MessageKey, channels::TextChannel},
    history::{
        HistoryRecord, HistoryService,
        timeline::{Index, Row, slot},
    },
};
use eframe::egui;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::mpsc,
};

#[cfg(all(test, windows))]
mod native_test;

const ESTIMATED_ROW_HEIGHT: f32 = 100.0;
const OVERSCAN: usize = 10;
const MAX_VISIBLE_ROWS: usize = 96;

#[derive(Default)]
pub(super) struct ChatTimeline {
    pub(super) index: Option<Index>,
    heights: [Heights; 3],
    width: f32,
    density: f32,
    opened: [bool; 3],
    pending: Option<mpsc::Receiver<anyhow::Result<LoadedWindow>>>,
    missing: HashSet<MessageKey>,
    requested: Vec<MessageKey>,
    pub(super) pin_previews: Vec<MessageKey>,
    pub(super) corrected_scroll: Option<(TextChannel, f32)>,
}

struct LoadedWindow {
    records: Vec<HistoryRecord>,
    downloads: HashMap<String, PathBuf>,
}

impl ChatTimeline {
    pub(super) fn configure(&mut self, channel: TextChannel, width: f32, density: f32) {
        if (self.width - width).abs() > 1.0 || self.density != density {
            self.heights = Default::default();
            self.width = width;
            self.density = density;
        }
        if let Some(index) = &self.index {
            self.heights[slot(channel)].ensure_length(index.rows(channel).len());
        }
    }

    pub(super) fn invalidate_layout(&mut self) {
        self.heights = Default::default();
        self.invalidate_reads();
    }

    pub(super) fn invalidate_reads(&mut self) {
        self.pending = None;
        self.missing.clear();
        self.requested.clear();
    }

    pub(super) fn visible(&self, channel: TextChannel, viewport: egui::Rect) -> Range<usize> {
        let heights = &self.heights[slot(channel)];
        let count = self
            .index
            .as_ref()
            .map_or(0, |index| index.rows(channel).len());
        let start = heights
            .row_at(viewport.min.y, count)
            .saturating_sub(OVERSCAN);
        let end = (heights.row_at(viewport.max.y, count) + OVERSCAN + 1)
            .min(start + MAX_VISIBLE_ROWS)
            .min(count);
        start..end
    }

    pub(super) fn offset(&self, channel: TextChannel, ordinal: usize) -> f32 {
        self.heights[slot(channel)].offset(ordinal)
    }

    pub(super) fn row_at(&self, channel: TextChannel, offset: f32) -> usize {
        let count = self
            .index
            .as_ref()
            .map_or(0, |index| index.rows(channel).len());
        self.heights[slot(channel)].row_at(offset, count)
    }

    pub(super) fn measure(&mut self, channel: TextChannel, ordinal: usize, height: f32) {
        self.heights[slot(channel)].measure(ordinal, height.max(20.0));
    }

    pub(super) fn initial_scroll(
        &mut self,
        channel: TextChannel,
        viewport_height: f32,
    ) -> Option<f32> {
        let count = self.index.as_ref()?.rows(channel).len();
        if std::mem::replace(&mut self.opened[slot(channel)], true) {
            return None;
        }
        Some((self.offset(channel, count) - viewport_height).max(0.0))
    }

    pub(super) fn poll(
        &mut self,
        messages: &mut Vec<ChatMessage>,
        downloaded: &mut HashMap<String, PathBuf>,
    ) -> anyhow::Result<()> {
        let Some(pending) = &self.pending else {
            return Ok(());
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!(tr!(history_loading_interrupted)))
            }
        };
        self.pending = None;
        let loaded = match result {
            Ok(loaded) => loaded,
            Err(error) => {
                self.missing.extend(self.requested.drain(..));
                return Err(error);
            }
        };
        downloaded.extend(loaded.downloads);
        let mut found = HashSet::new();
        for record in loaded.records {
            found.insert(MessageKey::from(&record.message));
            messages.push(record.message);
        }
        for key in self.requested.drain(..) {
            if !found.contains(&key) {
                self.missing.insert(key);
            }
        }
        Ok(())
    }

    pub(super) fn request(
        &mut self,
        storage: &HistoryService,
        room_id: &str,
        wanted: Vec<Row>,
        messages: &mut Vec<ChatMessage>,
        files: &Path,
        context: &egui::Context,
    ) {
        let keys: HashSet<_> = wanted.iter().map(|row| &row.key).collect();
        messages.retain(|message| keys.contains(&MessageKey::from(message)));
        self.missing.retain(|key| keys.contains(key));
        if self.pending.is_some() {
            return;
        }
        let loaded: HashSet<_> = messages.iter().map(MessageKey::from).collect();
        let mut requested = HashSet::new();
        let needed: Vec<_> = wanted
            .into_iter()
            .filter(|row| {
                !loaded.contains(&row.key)
                    && !self.missing.contains(&row.key)
                    && requested.insert(row.key.clone())
            })
            .collect();
        if needed.is_empty() {
            return;
        }
        self.requested = needed.iter().map(|row| row.key.clone()).collect();
        let (sender, receiver) = mpsc::sync_channel(1);
        let storage = storage.clone();
        let room_id = room_id.to_owned();
        let repaint = context.clone();
        let files = files.to_owned();
        std::thread::spawn(move || {
            let result = storage
                .timeline_rows(&room_id, &needed)
                .map_err(anyhow::Error::from_boxed)
                .map(|records| {
                    let downloads = records
                        .iter()
                        .flat_map(|record| record.message.files())
                        .filter_map(|attachment| {
                            crate::networking::files::existing_download(&files, attachment)
                                .map(|path| (attachment.id.clone(), path))
                        })
                        .collect();
                    LoadedWindow { records, downloads }
                });
            let _ = sender.send(result);
            repaint.request_repaint();
        });
        self.pending = Some(receiver);
    }
}

#[derive(Default)]
struct Heights {
    measured: HashMap<usize, f32>,
    tree: Vec<f32>,
}

impl Heights {
    fn ensure_length(&mut self, count: usize) {
        if self.tree.len() > count {
            return;
        }
        self.tree = vec![0.0; count.saturating_add(1).next_power_of_two()];
        for (&ordinal, &height) in &self.measured {
            add_height(&mut self.tree, ordinal, height - ESTIMATED_ROW_HEIGHT);
        }
    }

    fn measure(&mut self, ordinal: usize, height: f32) {
        let previous = self
            .measured
            .get(&ordinal)
            .copied()
            .unwrap_or(ESTIMATED_ROW_HEIGHT);
        if (height - previous).abs() > 0.25 {
            self.measured.insert(ordinal, height);
            add_height(&mut self.tree, ordinal, height - previous);
        }
    }

    fn offset(&self, ordinal: usize) -> f32 {
        let mut index = ordinal.min(self.tree.len().saturating_sub(1));
        let mut offset = ordinal as f32 * ESTIMATED_ROW_HEIGHT;
        while index != 0 {
            offset += self.tree[index];
            index &= index - 1;
        }
        offset
    }

    fn row_at(&self, offset: f32, count: usize) -> usize {
        let (mut first, mut end) = (0, count);
        while first < end {
            let middle = first + (end - first) / 2;
            if self.offset(middle + 1) <= offset {
                first = middle + 1;
            } else {
                end = middle;
            }
        }
        first
    }
}

fn add_height(tree: &mut [f32], ordinal: usize, delta: f32) {
    let mut index = ordinal + 1;
    while index < tree.len() {
        tree[index] += delta;
        index += index.isolate_lowest_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::HistoryStorage;
    use crate::identifiers::random_id;
    use std::time::{Duration, Instant};

    #[test]
    fn measured_rows_keep_scroll_positions_and_extend_the_index() {
        let mut heights = Heights::default();
        heights.ensure_length(1_000);
        heights.measure(5, 260.0);
        heights.measure(9, 40.0);
        assert_eq!(heights.offset(10), 1_100.0);
        assert_eq!(heights.row_at(510.0, 1_000), 5);
        assert_eq!(heights.row_at(760.0, 1_000), 6);
        heights.ensure_length(5_000);
        assert_eq!(heights.offset(10), 1_100.0);
        assert_eq!(heights.row_at(1_100.0, 5_000), 10);
    }

    #[test]
    fn cached_chat_window_loads_old_rows_and_releases_recent_message_bodies() {
        let directory =
            crate::storage::test_fixture_root().join(format!("timeline-{}", random_id()));
        std::fs::create_dir_all(&directory).unwrap();
        let room = "a".repeat(64);
        let storage = HistoryStorage::new(directory.clone());
        for number in 0..240 {
            let message = serde_json::from_value(serde_json::json!({
                "author":"writer", "name":"Рассказчик", "id":number.to_string(),
                "text":"Фрагмент большой комнаты", "timestamp":number,
            }))
            .unwrap();
            storage.append(&room, &message, number).unwrap();
        }
        let startup = storage.build_timeline(&room).unwrap();
        let channel = TextChannel::General;
        assert_eq!(startup.index.rows(channel).len(), 240);
        let mut bodies: Vec<_> = startup
            .recent
            .into_iter()
            .flatten()
            .map(|record| record.message)
            .collect();
        assert_eq!(bodies.last().unwrap().id, "239");
        assert!(bodies.len() < 50);
        let mut timeline = ChatTimeline {
            index: Some(startup.index),
            ..Default::default()
        };
        timeline.configure(channel, 700.0, 6.0);
        assert!(timeline.initial_scroll(channel, 500.0).unwrap() > 20_000.0);
        let key = MessageKey::from_parts("writer", "15");
        assert_eq!(
            timeline.index.as_ref().unwrap().location(&key),
            Some((channel, 15))
        );
        let range = timeline.visible(
            channel,
            egui::Rect::from_min_size(egui::pos2(0.0, 1400.0), egui::vec2(700.0, 500.0)),
        );
        let requested = timeline.index.as_ref().unwrap().rows(channel)[range.clone()].to_vec();
        let context = egui::Context::default();
        let storage: HistoryService = std::sync::Arc::new(storage);
        timeline.request(
            &storage,
            &room,
            requested,
            &mut bodies,
            &directory,
            &context,
        );
        assert!(bodies.is_empty());
        let deadline = Instant::now() + Duration::from_secs(3);
        while bodies.is_empty() {
            assert!(Instant::now() < deadline);
            timeline.poll(&mut bodies, &mut HashMap::new()).unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(bodies.len(), range.len());
        assert!(bodies.iter().any(|message| key.matches(message)));
        assert!(!bodies.iter().any(|message| message.id == "239"));
    }
}
