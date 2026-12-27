//! Format links and local timestamps for one page. New messages must not
//! move an older page that the user is currently reading.
use super::super::chat_web::Formatted;
use super::{Conversation, Delivery, Entry, MESSAGES_PER_PAGE};
use std::{cell::OnceCell, collections::VecDeque, ops::Range};

pub(super) struct DisplayedEntry {
    pub(super) body: Formatted,
    pub(super) time: Option<String>,
}

impl From<&Entry> for DisplayedEntry {
    fn from(entry: &Entry) -> Self {
        let body = Formatted::parse(&entry.message.text);
        let time = i64::try_from(entry.message.timestamp)
            .ok()
            .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
            .map(|timestamp| {
                timestamp
                    .to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%d.%m.%Y %H:%M")
                    .to_string()
            });
        Self { body, time }
    }
}

#[derive(Default)]
pub(super) struct Page {
    end: Option<usize>,
    displayed: OnceCell<VecDeque<DisplayedEntry>>,
}

impl Conversation {
    pub(super) fn hide(&mut self) {
        self.actions_open = false;
        // Keep the page position, but release formatted copies of links and text
        // while the list or another part of the application is open.
        self.page.displayed.take();
    }

    pub(super) fn latest(&self) -> bool {
        self.page.end.is_none()
    }

    pub(super) fn range(&self) -> Range<usize> {
        let end = self.page.end.unwrap_or(self.entries.len());
        end.saturating_sub(MESSAGES_PER_PAGE)..end
    }

    pub(super) fn show_latest(&mut self) {
        if !self.latest() {
            self.page = Page::default();
        }
    }

    pub(super) fn older(&mut self) {
        let end = self.range().start;
        if end > 0 {
            self.page.end = Some(end);
            self.page.displayed.take();
        }
    }

    pub(super) fn newer(&mut self) {
        if let Some(end) = self.page.end {
            let next = end.saturating_add(MESSAGES_PER_PAGE);
            self.page.end = (next < self.entries.len()).then_some(next);
            self.page.displayed.take();
        }
    }

    pub(super) fn visible_entries(&self) -> impl Iterator<Item = (&Entry, &DisplayedEntry)> {
        let entries = &self.entries[self.range()];
        let displayed = self
            .page
            .displayed
            .get_or_init(|| entries.iter().map(DisplayedEntry::from).collect());
        entries.iter().zip(displayed)
    }

    pub(super) fn receive_history(&mut self, entries: Vec<Entry>) {
        self.read_failed = false;
        self.page = Page::default();
        let live = std::mem::replace(&mut self.entries, entries);
        for entry in live {
            self.apply_entry(entry);
        }
    }

    pub(super) fn apply_entry(&mut self, entry: Entry) {
        if let Some(saved) = self
            .entries
            .iter_mut()
            .rev()
            .find(|saved| saved.same_message(&entry))
        {
            // A late Pending snapshot cannot undo a receipt. A receipt only
            // changes the delivery state, never the displayed message body.
            if saved.delivery == Delivery::Pending && saved.message == entry.message {
                saved.delivery = entry.delivery;
            }
            return;
        }
        // A bottom-anchored scrollable moves even on a partially filled page.
        // Pin it before appending, but never for a duplicate or delivery receipt.
        if self.latest() && !self.at_bottom && !self.entries.is_empty() {
            self.page.end = Some(self.entries.len());
        } else if self.latest()
            && let Some(displayed) = self.page.displayed.get_mut()
        {
            if displayed.len() == MESSAGES_PER_PAGE {
                displayed.pop_front();
            }
            displayed.push_back(DisplayedEntry::from(&entry));
        }
        self.entries.push(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::contacts::Message;

    fn incoming(number: usize) -> Entry {
        Entry {
            message: Message {
                id: format!("{number:022}"),
                text: format!("Message {number}"),
                timestamp: 1_798_000_000 + number as u64,
            },
            delivery: Delivery::Received,
        }
    }

    #[test]
    fn scrolled_latest_page_stays_put_until_navigation_even_if_incomplete() {
        for total in [3, MESSAGES_PER_PAGE, MESSAGES_PER_PAGE + 3] {
            let mut conversation = Conversation::new([12; 32]);
            conversation.receive_history((0..total).map(incoming).collect());
            conversation.at_bottom = false;
            let initial = conversation.range();
            assert_eq!(conversation.visible_entries().count(), initial.len());
            conversation.apply_entry(incoming(total - 1));
            assert!(conversation.latest(), "a duplicate must not pin the page");
            conversation.apply_entry(incoming(total));
            assert_eq!(conversation.range(), initial);
            assert_eq!(
                conversation.visible_entries().last().unwrap().0,
                &incoming(total - 1)
            );
            conversation.hide();
            conversation.apply_entry(incoming(total + 1));
            assert!(conversation.page.displayed.get().is_none());
            assert_eq!(conversation.range(), initial);
            conversation.newer();
            assert!(conversation.latest());
            assert_eq!(
                conversation.visible_entries().last().unwrap().0,
                &incoming(total + 1)
            );
        }
    }

    #[test]
    fn history_only_formats_the_visible_page_and_preserves_its_anchor() {
        let mut conversation = Conversation::new([12; 32]);
        let total = 3 * MESSAGES_PER_PAGE;
        conversation.apply_entry(incoming(total - 1));
        conversation.receive_history((0..total).map(incoming).collect());
        assert_eq!(conversation.entries.len(), total);
        assert!(conversation.page.displayed.get().is_none());
        assert_eq!(conversation.visible_entries().count(), MESSAGES_PER_PAGE);
        conversation.older();
        assert_eq!(
            conversation.range(),
            MESSAGES_PER_PAGE..2 * MESSAGES_PER_PAGE
        );
        let first = conversation.visible_entries().next().unwrap().0.clone();
        conversation.apply_entry(incoming(total));
        assert_eq!(conversation.visible_entries().next().unwrap().0, &first);
        conversation.newer();
        assert_eq!(conversation.range().end, total);
        conversation.newer();
        assert!(conversation.latest());
        assert_eq!(
            conversation.visible_entries().last().unwrap().0,
            &incoming(total)
        );
        conversation.apply_entry(incoming(total + 1));
        assert_eq!(conversation.visible_entries().count(), MESSAGES_PER_PAGE);
        assert_eq!(
            conversation.visible_entries().last().unwrap().0,
            &incoming(total + 1)
        );
    }
}
