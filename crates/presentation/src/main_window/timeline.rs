use super::{MainWindow, Message, chat::TimelineEntry};
use campfire_application::{
    chat::{
        room_actions::MessageTarget,
        timeline::{Anchor, Error, Request, Window},
    },
    contacts::RoomParticipant,
    room::{RoomInfo, RoomMessage, RoomWorkspace, TextChannel},
};
use iced::{
    Rectangle, Task, Vector,
    advanced::widget::{
        Operation, operate,
        operation::{Outcome, Scrollable},
    },
    widget::{
        Id,
        operation::{AbsoluteOffset, RelativeOffset, scroll_to, snap_to},
        scrollable::Viewport,
    },
};
use std::collections::VecDeque;

const EDGE: f32 = 125.0;
const INSET: f32 = 18.0;
const MAX_ROWS: usize = 96;

pub(super) fn scroll_id() -> Id {
    Id::new("chat")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Arrival {
    Received,
    Revision,
}

struct Loaded {
    channel: TextChannel,
    rows: VecDeque<TimelineEntry>,
    older: bool,
    newer: bool,
}

#[derive(Clone, Debug)]
pub(super) enum Placement {
    NearOldEdge(MessageTarget, f32),
    NearNewEdge(MessageTarget, f32),
    Center(MessageTarget),
}

#[derive(Clone, Debug)]
pub(super) struct Jump {
    pub room: String,
    pub channel: TextChannel,
    pub target: MessageTarget,
}

struct Pending {
    request: Request,
    placement: Placement,
}

#[derive(Default)]
pub(super) struct Timeline {
    ticket: u64,
    content_revision: u64,
    pending: Option<Pending>,
    loaded: Option<Loaded>,
    position: Option<f32>,
    placement: Option<Placement>,
    positioning: bool,
    pub failed: bool,
}

impl Timeline {
    pub(super) fn clear(&mut self) {
        *self = Self {
            ticket: self.ticket.wrapping_add(1),
            content_revision: self.content_revision.wrapping_add(1),
            ..Default::default()
        };
    }

    // Only the visible page and its message contents affect reply lookups.
    // Scroll events, audio meters and video repaints do not invalidate them.
    pub(super) fn content_revision(&self) -> u64 {
        self.content_revision
    }

    pub(super) fn browsing_archive(&self) -> bool {
        self.loaded.is_some()
    }

    pub(super) fn rows<'a>(
        &'a self,
        recent: &'a VecDeque<TimelineEntry>,
    ) -> &'a VecDeque<TimelineEntry> {
        self.loaded.as_ref().map_or(recent, |window| &window.rows)
    }

    pub(super) fn rows_mut(&mut self) -> impl Iterator<Item = &mut TimelineEntry> {
        self.loaded.iter_mut().flat_map(|window| &mut window.rows)
    }

    pub(super) fn window_visible_at_bottom(&self) -> bool {
        self.pending.is_none()
            && self.placement.is_none()
            && self.loaded.as_ref().is_none_or(|window| !window.newer)
            && self.position.is_none_or(|position| position <= 2.0)
    }

    fn edge(
        &mut self,
        recent: &VecDeque<TimelineEntry>,
        channel: TextChannel,
        viewport: Viewport,
    ) -> Option<(Anchor, Placement)> {
        let current = viewport.absolute_offset().y;
        let previous = self.position.replace(current);
        if self.pending.is_some() || self.placement.is_some() {
            return None;
        }
        let (older, newer) = self
            .loaded
            .as_ref()
            .map_or((true, false), |window| (window.older, window.newer));
        let rows = self.rows(recent);
        let from_top = viewport.absolute_offset_reversed().y;
        if from_top <= EDGE && older && current > previous.unwrap_or(0.0) {
            let first = rows.iter().find(|row| row.message.channel == channel)?;
            let target = MessageTarget::from(&first.message);
            return Some((
                Anchor::Before(target.clone()),
                Placement::NearOldEdge(target, from_top),
            ));
        }
        if current <= EDGE && newer && previous.is_some_and(|previous| current < previous) {
            let last = rows
                .iter()
                .rev()
                .find(|row| row.message.channel == channel)?;
            let target = MessageTarget::from(&last.message);
            return Some((
                Anchor::After(target.clone()),
                Placement::NearNewEdge(target, current),
            ));
        }
        None
    }

    fn submit(
        &mut self,
        workspace: &mut impl RoomWorkspace,
        room: &RoomInfo,
        channel: TextChannel,
        anchor: Anchor,
        placement: Placement,
    ) {
        self.ticket = self.ticket.wrapping_add(1);
        self.pending = None;
        self.placement = None;
        self.positioning = false;
        let request = Request {
            session: room.session_id,
            channel,
            ticket: self.ticket,
            anchor,
        };
        self.failed = workspace.read_timeline(request.clone()).is_err();
        if !self.failed {
            self.pending = Some(Pending { request, placement });
        }
    }

    pub(super) fn apply(
        &mut self,
        request: Request,
        result: Result<Window, Error>,
        zone: &jiff::tz::TimeZone,
        members: &[RoomParticipant],
    ) {
        if self
            .pending
            .as_ref()
            .is_none_or(|pending| pending.request != request)
        {
            return;
        }
        let pending = self.pending.take().expect("timeline request was checked");
        match result {
            Ok(window) if !window.messages.is_empty() => {
                self.content_revision = self.content_revision.wrapping_add(1);
                self.position = None;
                self.loaded = Some(Loaded {
                    channel: window.channel,
                    rows: window
                        .messages
                        .into_iter()
                        .map(|message| TimelineEntry::new(message, zone, members))
                        .collect(),
                    older: window.has_older,
                    newer: window.has_newer,
                });
                self.placement = Some(pending.placement);
            }
            _ => self.failed = true,
        }
    }

    pub(super) fn apply_message(
        &mut self,
        recent: &mut VecDeque<TimelineEntry>,
        message: RoomMessage,
        arrival: Arrival,
        zone: &jiff::tz::TimeZone,
        members: &[RoomParticipant],
    ) {
        self.content_revision = self.content_revision.wrapping_add(1);
        let previous = recent.iter_mut().find(|entry| {
            entry.message.author_id == message.author_id && entry.message.id == message.id
        });
        // A revision can belong to a page that is no longer in the recent tail.
        let insert = arrival == Arrival::Received && previous.is_none();
        self.apply_live(&message, zone, members, insert);
        if let Some(previous) = previous {
            previous.replace(message, zone, members);
        } else if insert {
            if recent.len() == super::MAX_VISIBLE_MESSAGES {
                recent.pop_front();
            }
            recent.push_back(TimelineEntry::new(message, zone, members));
        }
    }

    fn apply_live(
        &mut self,
        message: &RoomMessage,
        zone: &jiff::tz::TimeZone,
        members: &[RoomParticipant],
        new: bool,
    ) {
        let following = self.window_visible_at_bottom();
        let Some(window) = self
            .loaded
            .as_mut()
            .filter(|window| window.channel == message.channel)
        else {
            return;
        };
        if let Some(entry) = window.rows.iter_mut().find(|entry| {
            entry.message.author_id == message.author_id && entry.message.id == message.id
        }) {
            entry.replace(message.clone(), zone, members);
        } else if new {
            if following && !window.newer {
                if window.rows.len() == MAX_ROWS {
                    window.rows.pop_front();
                    window.older = true;
                }
                window
                    .rows
                    .push_back(TimelineEntry::new(message.clone(), zone, members));
            } else {
                window.newer = true;
            }
        }
    }

    pub(super) fn position_after_layout(&mut self, visible: bool) -> Option<Task<Message>> {
        // Keep the anchor until the measurement is accepted. If the chat
        // disappears, its old layout may no longer fit when it returns.
        if !visible {
            if std::mem::take(&mut self.positioning) {
                self.ticket = self.ticket.wrapping_add(1);
            }
            return None;
        }
        if self.positioning {
            return None;
        }
        let placement = self.placement.as_ref()?;
        self.positioning = true;
        let ticket = self.ticket;
        let target = match placement {
            Placement::NearOldEdge(anchor, _)
            | Placement::NearNewEdge(anchor, _)
            | Placement::Center(anchor) => anchor,
        };
        let Some(row) = self
            .loaded
            .as_ref()
            .and_then(|window| window.rows.iter().find(|row| target.matches(&row.message)))
        else {
            return Some(self.position_set(ticket, None));
        };
        Some(
            operate(Locate {
                anchor: row.widget_id.clone(),
                placement: placement.clone(),
                viewport: None,
                row: None,
            })
            .map(move |offset| Message::TimelinePosition(ticket, offset)),
        )
    }

    pub(super) fn position_set(&mut self, ticket: u64, offset: Option<f32>) -> Task<Message> {
        if self.ticket != ticket || !self.positioning {
            return Task::none();
        }
        self.placement = None;
        self.positioning = false;
        self.position = offset;
        if let Some(y) = offset {
            scroll_to(scroll_id(), AbsoluteOffset { x: 0.0, y })
        } else {
            snap_to(scroll_id(), RelativeOffset::START)
        }
    }
}

pub(super) fn on_scroll<Workspace: RoomWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    viewport: Viewport,
) {
    let Some(room) = state.room.as_ref() else {
        return;
    };
    let channel = state.drafts.channel();
    if let Some((anchor, placement)) = state.timeline.edge(&state.messages, channel, viewport) {
        state
            .timeline
            .submit(&mut state.workspace, room, channel, anchor, placement);
    }
}

pub(super) fn jump<Workspace: RoomWorkspace, Exporter>(
    state: &mut MainWindow<Workspace, Exporter>,
    target: MessageTarget,
    channel: TextChannel,
) {
    let Some(room) = state.room.as_ref() else {
        return;
    };
    state.timeline.submit(
        &mut state.workspace,
        room,
        channel,
        Anchor::At(target.clone()),
        Placement::Center(target),
    );
}

struct Locate {
    anchor: Id,
    placement: Placement,
    viewport: Option<(Rectangle, Rectangle)>,
    row: Option<Rectangle>,
}

#[test]
fn hidden_chat_remeasures_the_anchor_and_ignores_late_results_after_a_room_change() {
    let message = RoomMessage {
        author_id: "peer".into(),
        id: "anchor".into(),
        author: "Peer".into(),
        text: "Archived message".into(),
        media: None,
        media_payload: None,
        timestamp: 0,
        edited: false,
        channel: TextChannel::default(),
        own: false,
        deleted: false,
        editable: false,
        reply_to: None,
        reactions: vec![],
        attachments: vec![],
    };
    let mut timeline = Timeline {
        placement: Some(Placement::Center((&message).into())),
        loaded: Some(Loaded {
            channel: message.channel,
            rows: VecDeque::from([TimelineEntry::new(message, &jiff::tz::TimeZone::UTC, &[])]),
            older: false,
            newer: false,
        }),
        ..Timeline::default()
    };
    assert!(timeline.position_after_layout(false).is_none());
    assert!(!timeline.window_visible_at_bottom());
    assert!(timeline.position_after_layout(true).is_some());
    let old = timeline.ticket;
    assert!(timeline.position_after_layout(true).is_none());
    assert!(timeline.position_after_layout(false).is_none());
    let _ = timeline.position_set(old, Some(99.));
    assert!(timeline.position_after_layout(true).is_some());
    let restored = timeline.ticket;
    let _ = timeline.position_set(old, Some(99.));
    assert!(timeline.position.is_none());
    let _ = timeline.position_set(restored, Some(42.));
    assert_eq!(timeline.position, Some(42.));
    assert!(timeline.position_after_layout(true).is_none());
    timeline.clear();
    let _ = timeline.position_set(restored, Some(42.));
    assert!(timeline.position.is_none());
}

impl Operation<Option<f32>> for Locate {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation<Option<f32>>)) {
        visit(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.anchor) {
            self.row = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        _translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&scroll_id()) {
            self.viewport = Some((bounds, content));
        }
    }

    fn finish(&self) -> Outcome<Option<f32>> {
        Outcome::Some(
            self.viewport
                .zip(self.row)
                .map(|((viewport, content), row)| {
                    let row_top = row.y - content.y;
                    let top = match self.placement {
                        Placement::NearOldEdge(_, distance) => row_top - INSET + distance,
                        Placement::NearNewEdge(_, distance) => {
                            row_top + row.height + INSET - viewport.height - distance
                        }
                        Placement::Center(_) => {
                            row_top - (viewport.height - row.height).max(0.0) / 2.0
                        }
                    };
                    let span = (content.height - viewport.height).max(0.0);
                    (span - top).clamp(0.0, span)
                }),
        )
    }
}
