use super::channel_index;
use campfire_application::{
    chat::drafts::RoomDraftSnapshot,
    room::{RoomWorkspace, TextChannel},
    session::QueueUnavailable,
};
use iced::{Subscription, time};
use std::time::{Duration, Instant};

const SAVE_DELAY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Drafts(Option<RoomDrafts>);

struct RoomDrafts {
    room_id: String,
    snapshot: RoomDraftSnapshot,
    changed_at: Option<Instant>,
}

impl Drafts {
    pub(super) fn restore(&mut self, room_id: String, snapshot: RoomDraftSnapshot) {
        self.0 = Some(RoomDrafts {
            room_id,
            snapshot,
            changed_at: None,
        });
    }

    pub(super) fn channel(&self) -> TextChannel {
        self.0
            .as_ref()
            .map(|drafts| drafts.snapshot.selected)
            .unwrap_or_default()
    }

    pub(super) fn text(&self) -> &str {
        self.0.as_ref().map_or("", |drafts| {
            drafts.snapshot.texts[channel_index(drafts.snapshot.selected)].as_str()
        })
    }

    pub(super) fn select(&mut self, channel: TextChannel) {
        if let Some(drafts) = &mut self.0
            && drafts.snapshot.selected != channel
        {
            drafts.snapshot.selected = channel;
            drafts.changed_at = Some(Instant::now());
        }
    }

    pub(super) fn edit(&mut self, text: String) {
        if let Some(drafts) = &mut self.0 {
            let current = &mut drafts.snapshot.texts[channel_index(drafts.snapshot.selected)];
            if *current != text {
                *current = text;
                drafts.changed_at = Some(Instant::now());
            }
        }
    }

    pub(super) fn save_tick(&self) -> Subscription<()> {
        if let Some(edited_at) = self.0.as_ref().and_then(|drafts| drafts.changed_at) {
            return time::every(SAVE_DELAY).with(edited_at).map(|_| ());
        }
        Subscription::none()
    }

    pub(super) fn flush(
        &mut self,
        workspace: &mut impl RoomWorkspace,
        force: bool,
    ) -> Result<(), QueueUnavailable> {
        let Some(drafts) = &mut self.0 else {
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
