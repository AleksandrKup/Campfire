use super::channel_index;
use campfire_application::{
    chat::drafts::RoomDraftSnapshot,
    room::{RoomWorkspace, TextChannel},
    session::QueueUnavailable,
};
use iced::{Subscription, time, widget::text_editor};
use std::{
    ops::Range,
    time::{Duration, Instant},
};

const SAVE_DELAY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Drafts {
    room: Option<RoomDrafts>,
    editors: [text_editor::Content; TextChannel::ALL.len()],
}

struct RoomDrafts {
    room_id: String,
    snapshot: RoomDraftSnapshot,
    changed_at: Option<Instant>,
}

impl Drafts {
    pub(super) fn restore(&mut self, room_id: String, snapshot: RoomDraftSnapshot) {
        self.editors = snapshot.texts.each_ref().map(|text| {
            let mut editor = text_editor::Content::with_text(text);
            editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
            editor
        });
        self.room = Some(RoomDrafts {
            room_id,
            snapshot,
            changed_at: None,
        });
    }

    pub(super) fn channel(&self) -> TextChannel {
        self.room
            .as_ref()
            .map(|drafts| drafts.snapshot.selected)
            .unwrap_or_default()
    }

    pub(super) fn text(&self) -> &str {
        self.room.as_ref().map_or("", |drafts| {
            drafts.snapshot.texts[channel_index(drafts.snapshot.selected)].as_str()
        })
    }

    pub(super) fn select(&mut self, channel: TextChannel) {
        if let Some(drafts) = &mut self.room
            && drafts.snapshot.selected != channel
        {
            drafts.snapshot.selected = channel;
            drafts.changed_at = Some(Instant::now());
        }
    }

    pub(super) fn edit(&mut self, text: String) {
        if let Some(drafts) = &mut self.room {
            let current = &mut drafts.snapshot.texts[channel_index(drafts.snapshot.selected)];
            if *current != text {
                let mut editor = text_editor::Content::with_text(&text);
                editor.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                self.editors[channel_index(drafts.snapshot.selected)] = editor;
                *current = text;
                drafts.changed_at = Some(Instant::now());
            }
        }
    }

    pub(super) fn content(&self) -> &text_editor::Content {
        &self.editors[channel_index(self.channel())]
    }

    pub(super) fn perform(&mut self, action: text_editor::Action) {
        let Some(drafts) = &mut self.room else { return };
        let index = channel_index(drafts.snapshot.selected);
        let edited = action.is_edit();
        self.editors[index].perform(action);
        if edited {
            let text = self.editors[index].text();
            if drafts.snapshot.texts[index] != text {
                drafts.snapshot.texts[index] = text;
                drafts.changed_at = Some(Instant::now());
            }
        }
    }

    pub(super) fn selection(&self) -> Range<usize> {
        let content = self.content();
        let cursor = content.cursor();
        let position = |position: text_editor::Position| {
            content
                .lines()
                .take(position.line)
                .map(|line| {
                    line.text.len()
                        + if line.ending == text_editor::LineEnding::None {
                            1
                        } else {
                            line.ending.as_str().len()
                        }
                })
                .sum::<usize>()
                + position.column
        };
        let start = position(cursor.position);
        let end = cursor.selection.map(position).unwrap_or(start);
        let range = start.min(end)..start.max(end);
        // Double/triple clicks store a word/line selection in the native editor.
        // Its copied text includes the expanded boundaries, unlike cursor anchors.
        if let Some(selected) = content.selection()
            && !selected.is_empty()
            && self.text().get(range.clone()) != Some(selected.as_str())
            && let Some((start, _)) = self
                .text()
                .match_indices(&selected)
                .find(|(start, _)| *start <= range.start && *start + selected.len() >= range.end)
        {
            return start..start + selected.len();
        }
        range
    }

    pub(super) fn move_cursor_to(&mut self, byte: usize) {
        let index = channel_index(self.channel());
        let mut remaining = byte.min(self.text().len());
        let mut position = text_editor::Position { line: 0, column: 0 };
        for (line_index, line) in self.editors[index].lines().enumerate() {
            position = text_editor::Position {
                line: line_index,
                column: remaining.min(line.text.len()),
            };
            if remaining <= line.text.len() {
                break;
            }
            remaining = remaining.saturating_sub(
                line.text.len()
                    + if line.ending == text_editor::LineEnding::None {
                        1
                    } else {
                        line.ending.as_str().len()
                    },
            );
        }
        self.editors[index].move_to(text_editor::Cursor {
            position,
            selection: None,
        });
    }

    pub(super) fn save_tick(&self) -> Subscription<()> {
        if let Some(edited_at) = self.room.as_ref().and_then(|drafts| drafts.changed_at) {
            return time::every(SAVE_DELAY).with(edited_at).map(|_| ());
        }
        Subscription::none()
    }

    pub(super) fn flush(
        &mut self,
        workspace: &mut impl RoomWorkspace,
        force: bool,
    ) -> Result<(), QueueUnavailable> {
        let Some(drafts) = &mut self.room else {
            return Ok(());
        };
        if let Some(changed_at) = drafts.changed_at
            && (force || changed_at.elapsed() >= SAVE_DELAY)
        {
            workspace.save_drafts(drafts.room_id.clone(), drafts.snapshot.clone())?;
            drafts.changed_at = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restored(text: &str) -> Drafts {
        let mut drafts = Drafts::default();
        let mut snapshot = RoomDraftSnapshot::default();
        snapshot.texts[0] = text.into();
        drafts.restore("room".into(), snapshot);
        drafts
    }

    #[test]
    fn multiline_edits_and_channel_switch_keep_saved_text_and_cursor() {
        use text_editor::{Action, Edit};
        let mut drafts = restored("Первая строка");
        drafts.perform(Action::Edit(Edit::Enter));
        drafts.perform(Action::Edit(Edit::Paste("Вторая 👩‍💻".to_owned().into())));
        assert_eq!(drafts.text(), "Первая строка\nВторая 👩‍💻");
        let cursor = drafts.content().cursor();
        drafts.select(TextChannel::Games);
        drafts.perform(Action::Edit(Edit::Paste(
            "Игры\nчерновик".to_owned().into(),
        )));
        drafts.select(TextChannel::General);
        assert_eq!(drafts.content().cursor(), cursor);
        assert_eq!(drafts.content().text(), drafts.text());
        let snapshot = drafts.room.as_ref().unwrap().snapshot.clone();
        let mut reopened = Drafts::default();
        reopened.restore("room".into(), snapshot);
        assert_eq!(reopened.text(), "Первая строка\nВторая 👩‍💻");
        reopened.select(TextChannel::Games);
        assert_eq!(reopened.text(), "Игры\nчерновик");
        reopened.edit(String::new());
        assert!(reopened.content().is_empty());
        reopened.select(TextChannel::General);
        assert!(!reopened.content().is_empty());
    }

    #[test]
    fn mentions_replace_multiline_unicode_selection_and_restore_cursor() {
        let mut drafts = restored("начало\r\nя👩‍💻е\u{301} конец");
        let selected = "я👩‍💻е\u{301}";
        drafts.editors[0].move_to(text_editor::Cursor {
            position: text_editor::Position {
                line: 1,
                column: selected.len(),
            },
            selection: Some(text_editor::Position { line: 1, column: 0 }),
        });
        let range = drafts.selection();
        assert_eq!(&drafts.text()[range.clone()], selected);
        let identity = "a".repeat(64);
        let mut edited = drafts.text().to_owned();
        let cursor =
            campfire_application::chat::mentions::insert(&mut edited, range, &identity).unwrap();
        drafts.edit(edited);
        drafts.move_cursor_to(cursor);
        assert_eq!(drafts.selection(), cursor..cursor);
        drafts.perform(text_editor::Action::Edit(text_editor::Edit::Insert('!')));
        assert_eq!(drafts.text().as_bytes()[cursor], b'!');
        assert!(drafts.text().starts_with("начало\r\n"));
        assert!(drafts.text().ends_with("конец"));
    }

    #[test]
    fn word_selection_supplies_full_range_to_mentions() {
        let mut drafts = restored("одно слово конец");
        drafts.move_cursor_to("одно сл".len());
        drafts.perform(text_editor::Action::SelectWord);
        let selected = drafts.content().selection().unwrap();
        assert_eq!(&drafts.text()[drafts.selection()], selected);
    }
}
