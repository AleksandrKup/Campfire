use super::{Controller, Output, Session};
use crate::{
    chat::{
        ChatMessage, MessageKey,
        reactions::{ReactionChange, ReactionState},
        revisions::{MessageChange, MessageOperation},
    },
    profile_settings::Settings,
};
use campfire_application::{
    chat::room_actions::{
        ChatAction, ChatActionError, ChatActionResult, ChatContext, MessageTarget, PinPreview,
        PinScope,
    },
    history::MessageChangeJob,
    room::{
        RoomEvent,
        notice::{Delivery, Notice},
    },
    session::QueueUnavailable,
};
use campfire_infrastructure::storage::{JsonSaveOutcome, save_json_with_outcome};
use campfire_networking::{
    history::{HistoryService, Index, SaveEvent, Startup},
    room::{Command, Event},
    session::{ClosingRevision, RoomConnection},
};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
};

const MAX_PENDING_CHANGES: usize = 64;

#[derive(Default)]
pub(super) struct Changes {
    pending: VecDeque<PendingChange>,
    active: Option<ActiveChange>,
    publications: VecDeque<MessageChange>,
    closing_revisions: Vec<ClosingRevision>,
    context: Option<ContextRead>,
}

impl Changes {
    fn saving(&self) -> bool {
        self.active.is_some() || !self.pending.is_empty()
    }

    pub(super) fn busy_for_update(&self) -> bool {
        self.saving() || !self.publications.is_empty()
    }

    fn poll_save(&mut self, room: &str, history: &HistoryService) -> Option<(bool, SaveEvent)> {
        if let Some(active) = &mut self.active {
            let event = active.job.poll()?;
            let local = active.local;
            if matches!(event, SaveEvent::Retrying) {
                active.retrying = true;
            } else {
                self.active = None;
            }
            return Some((local, event));
        }
        let pending = self.pending.pop_front()?;
        match history.save_message_change(room.to_owned(), pending.author, pending.change) {
            Ok(job) => {
                self.active = Some(ActiveChange {
                    local: pending.local,
                    retrying: false,
                    job,
                });
                None
            }
            Err(error) => Some((pending.local, SaveEvent::Failed(error.to_string()))),
        }
    }

    fn prepare_exit(&mut self, connection: &RoomConnection) -> Result<(), QueueUnavailable> {
        let pending = self.publications.len()
            + self.pending.iter().filter(|change| change.local).count()
            + usize::from(self.active.as_ref().is_some_and(|job| job.local));
        for _ in 0..pending {
            self.closing_revisions
                .push(connection.reserve_closing_revision()?);
        }
        Ok(())
    }

    fn finish_closing_revision(&mut self, event: &SaveEvent) -> anyhow::Result<()> {
        // Retrying is not terminal. The same write will complete or fail later.
        if matches!(event, SaveEvent::Retrying) {
            return Ok(());
        }
        let slot = self.closing_revisions.pop();
        if let (Some(slot), SaveEvent::Saved(message)) = (slot, event) {
            let change = MessageChange::from_snapshot(message)?
                .ok_or_else(|| anyhow::anyhow!("Missing saved revision"))?;
            slot.publish(change);
        }
        Ok(())
    }

    pub(super) fn has_capacity(&self) -> bool {
        self.pending.len() < MAX_PENDING_CHANGES
    }

    fn queue_remote(&mut self, index: &Index, author: String, change: MessageChange) {
        if index
            .row(&MessageKey::from_parts(&author, &change.message_id))
            .is_some()
        {
            self.pending.push_back(PendingChange {
                author,
                change,
                local: false,
            });
        }
    }
}

/// A room can disconnect while a chat message is still being written. Keep
/// its receiver, but release all media, connection and playback resources.
#[derive(Default)]
pub(super) struct RetiredWrites(Vec<RetiredRoom>);

type RemainingHistory = Box<dyn FnOnce(&str) -> Option<anyhow::Result<Startup>> + Send>;

#[derive(Default)]
struct RetiredHistory {
    index: Index,
    reactions: ReactionState,
    startup: Option<RemainingHistory>,
}

struct RetiredRoom {
    id: String,
    own_id: String,
    changes: Changes,
    archive: RetiredHistory,
    events: Receiver<Event>,
    waiters: Vec<mpsc::Sender<()>>,
    retired_at: std::time::Instant,
}

impl RetiredRoom {
    fn advance_revisions(
        &mut self,
        history: &HistoryService,
        exiting: bool,
        report: &mut impl FnMut(RoomEvent),
    ) {
        // Publish only through reservations made before the original
        // connection was dropped. Never use a replacement room.
        for change in self.changes.publications.drain(..) {
            if let Some(slot) = self.changes.closing_revisions.pop() {
                slot.publish(change);
            }
        }
        while let Some((local, event)) = self.changes.poll_save(&self.id, history) {
            if local && let Err(error) = self.changes.finish_closing_revision(&event) {
                eprintln!("finish room revision: {error}");
                report(RoomEvent::Status(Notice::RevisionFailed));
            }
            match event {
                SaveEvent::Saved(message) if message.is_deleted() => self
                    .archive
                    .index
                    .mark_deleted(&MessageKey::from(message.as_ref())),
                SaveEvent::Retrying => report(RoomEvent::Status(Notice::HistoryWritePending)),
                SaveEvent::Failed(error) => {
                    eprintln!("finish room history: {error}");
                    report(RoomEvent::Status(Notice::RevisionFailed));
                }
                _ => {}
            }
        }
        // Confirmed exit cancels a known failed write, never a slow first
        // attempt or an ordinary rewrite conflict.
        if exiting
            && let Some(active) = &self.changes.active
            && active.retrying
        {
            if active.local {
                self.changes.closing_revisions.pop();
            }
            self.changes.active = None;
        }
    }

    fn reaction(
        &mut self,
        history: &HistoryService,
        actor: String,
        change: ReactionChange,
        report: &mut impl FnMut(RoomEvent),
    ) {
        let local = actor == self.own_id;
        if let Err(error) = self.archive.reactions.record(
            history,
            &self.id,
            &self.archive.index,
            actor,
            change,
            local,
        ) {
            // A retired session must never complete an action in the new room.
            report(RoomEvent::ReactionFailed {
                error,
                local: false,
            });
        }
    }

    fn drain(&mut self, history: &HistoryService, report: &mut impl FnMut(RoomEvent)) -> bool {
        // Process a bounded batch. If a save is slow, leave later changes in
        // the bounded receiver and let the writer apply backpressure.
        for _ in 0..MAX_PENDING_CHANGES {
            if !self.changes.has_capacity() {
                return false;
            }
            let (author, change) = match self.events.try_recv() {
                Ok(Event::MessageChanged { author, change }) => (author, change),
                Ok(Event::Message(message)) => {
                    if self
                        .archive
                        .index
                        .add(&message, None, crate::clock::timestamp())
                    {
                        for (actor, change) in self
                            .archive
                            .reactions
                            .take_pending(&MessageKey::from(&message))
                        {
                            self.reaction(history, actor, change, report);
                        }
                        continue;
                    }
                    let Ok(Some(change)) = MessageChange::from_snapshot(&message) else {
                        continue;
                    };
                    (message.author, change)
                }
                Ok(Event::Ready { own_id, .. }) => {
                    self.own_id = own_id;
                    // Closing while opening can leave Ready itself in the queue.
                    if let Some(startup) = self.archive.startup.take() {
                        if let Some(Ok(snapshot)) = startup(&self.id) {
                            self.archive.index = snapshot.index;
                        }
                        if let Some(event) = self.archive.reactions.load_for_room(
                            history,
                            &self.id,
                            &self.archive.index,
                        ) {
                            report(event);
                        }
                    }
                    continue;
                }
                Ok(Event::Reaction { actor, change }) => {
                    self.reaction(history, actor, change, report);
                    continue;
                }
                Ok(_) => continue,
                Err(TryRecvError::Disconnected) => return true,
                Err(TryRecvError::Empty) => return false,
            };
            // Local changes were persisted before being published.
            if author != self.own_id {
                self.changes
                    .queue_remote(&self.archive.index, author, change);
            }
        }
        false
    }
}

impl RetiredWrites {
    fn retain(
        &mut self,
        id: String,
        own_id: String,
        mut changes: Changes,
        archive: RetiredHistory,
        events: Receiver<Event>,
    ) {
        changes.context = None;
        self.0.push(RetiredRoom {
            id,
            own_id,
            changes,
            archive,
            events,
            waiters: Vec::new(),
            retired_at: std::time::Instant::now(),
        });
    }

    /// Reopening only waits for prior sessions of the same room. The
    /// receiver disconnects after the last applicable worker has finished.
    pub(super) fn wait_for(&mut self, id: &str) -> Option<Receiver<()>> {
        let (sender, receiver) = mpsc::channel();
        let mut waiting = false;
        for previous in self.0.iter_mut().filter(|room| room.id == id) {
            previous.waiters.push(sender.clone());
            waiting = true;
        }
        waiting.then_some(receiver)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn awaiting_publication(&self) -> bool {
        self.0.iter().any(|room| {
            !room.changes.closing_revisions.is_empty()
                && room.retired_at.elapsed() < campfire_networking::room::closing_write_budget()
        })
    }

    fn poll(&mut self, history: &HistoryService, exiting: bool, mut report: impl FnMut(RoomEvent)) {
        // Reaction journals share a disk lock across rooms. Publish ready
        // revisions first, even when an older room has tail events. While
        // waiting for local writes, defer draining for at most their budget.
        for room in &mut self.0 {
            room.advance_revisions(history, exiting, &mut report);
        }
        if self.awaiting_publication() {
            return;
        }
        self.0.retain_mut(|room| {
            let finished = room.drain(history, &mut report);
            if room.changes.active.is_none() && !room.changes.pending.is_empty() {
                room.advance_revisions(history, exiting, &mut report);
            }
            !finished || room.changes.saving()
        });
    }
}

impl Controller {
    pub(super) fn retire_room(&mut self) {
        self.history_activity.retire();
        if let Some(mut session) = self.room.take()
            && let Some(id) = session
                .room
                .take()
                .map(|room| room.id)
                .or_else(|| session.opening_room_id.take())
        {
            if session.message_changes.prepare_exit(&session.connection)
                == Err(QueueUnavailable::Full)
            {
                self.output
                    .send(RoomEvent::Status(Notice::QueueFull(Delivery::Revision)));
            }
            self.retired_writes.retain(
                id,
                std::mem::take(&mut session.own_id),
                std::mem::take(&mut session.message_changes),
                RetiredHistory {
                    index: std::mem::take(&mut session.index),
                    reactions: std::mem::take(&mut session.reactions),
                    startup: session.invite.is_none().then(|| {
                        Box::new(session.connection.remaining_history()) as RemainingHistory
                    }),
                },
                session.connection.take_remaining_events(),
            );
        }
    }

    pub(super) fn poll_retired_writes(&mut self) {
        self.retired_writes
            .poll(&self.history, false, |event| self.output.send(event));
    }

    pub(super) fn finish_history(&mut self) {
        while !self.retired_writes.is_empty() {
            self.retired_writes.poll(&self.history, true, |_| {});
            if !self.retired_writes.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        if !self.history.flush_pending_messages() {
            eprintln!("could not save pending room history on exit");
        }
    }
}

struct PendingChange {
    author: String,
    change: MessageChange,
    local: bool,
}

struct ActiveChange {
    local: bool,
    retrying: bool,
    job: Box<dyn MessageChangeJob<Event = SaveEvent>>,
}

static CONTEXT_READING: AtomicBool = AtomicBool::new(false);

struct ContextPermit;

impl Drop for ContextPermit {
    fn drop(&mut self) {
        CONTEXT_READING.store(false, Ordering::Release);
    }
}

struct ContextRead {
    ticket: u64,
    keys: Vec<MessageKey>,
    personal_pins: Vec<MessageTarget>,
    changed_messages: HashMap<MessageKey, ChatMessage>,
    receive: Receiver<Result<Vec<ChatMessage>, ChatActionError>>,
}

impl ContextRead {
    fn start(
        ticket: u64,
        keys: Vec<MessageKey>,
        personal_pins: Vec<MessageTarget>,
        read: impl FnOnce() -> Result<Vec<ChatMessage>, ChatActionError> + Send + 'static,
    ) -> Result<Self, ChatActionError> {
        // A slow filesystem read may outlive its room. Keep one process-wide worker
        // even when that room is replaced; dropping the receiver never joins it.
        CONTEXT_READING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| ChatActionError::Queue(QueueUnavailable::Full))?;
        let permit = ContextPermit;
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("campfire-chat-context".into())
            .spawn(move || {
                let _permit = permit;
                let _ = send.send(read());
            })
            .map_err(history_failure)?;
        Ok(Self {
            ticket,
            keys,
            personal_pins,
            changed_messages: HashMap::new(),
            receive,
        })
    }
}

impl Controller {
    pub(super) fn apply_chat_action(&mut self, action: ChatAction) {
        let context_ticket = match &action {
            ChatAction::LoadContext { ticket, .. } => Some(*ticket),
            _ => None,
        };
        let result = self.chat_action(action);
        match result {
            Ok(Some(result)) => self.output.send(RoomEvent::ChatAction(Ok(result))),
            Err(error) => self
                .output
                .send(RoomEvent::ChatAction(match context_ticket {
                    Some(ticket) => Ok(ChatActionResult::Context {
                        ticket,
                        result: Err(error),
                    }),
                    None => Err(error),
                })),
            Ok(None) => {}
        }
    }

    fn chat_action(
        &mut self,
        action: ChatAction,
    ) -> Result<Option<ChatActionResult>, ChatActionError> {
        let session = self.room.as_mut().ok_or(ChatActionError::NotConnected)?;
        let room = session.room.as_ref().ok_or(ChatActionError::NotConnected)?;
        match action {
            ChatAction::LoadContext { ticket, targets } => {
                // A context read is bounded by the virtual viewport, never the full archive.
                let keys: Vec<_> = targets.iter().take(96).map(key).collect();
                let personal_pins = self
                    .settings
                    .pinned_messages
                    .in_room(&room.id)
                    .map(|pin| target(&pin.key))
                    .collect();
                let rows: Vec<_> = keys
                    .iter()
                    .filter_map(|key| session.index.row(key))
                    .filter(|row| !row.deleted)
                    .cloned()
                    .collect();
                if rows.is_empty() {
                    return Ok(Some(ChatActionResult::Context {
                        ticket,
                        result: Ok(ChatContext {
                            personal_pins,
                            references: keys
                                .iter()
                                .map(|key| PinPreview {
                                    target: target(key),
                                    message: None,
                                })
                                .collect(),
                        }),
                    }));
                }
                if session.message_changes.context.is_some() {
                    return Err(ChatActionError::Queue(QueueUnavailable::Full));
                }
                let room_id = room.id.clone();
                let history = self.history.clone();
                session.message_changes.context = Some(ContextRead::start(
                    ticket,
                    keys,
                    personal_pins,
                    move || {
                        history
                            .timeline_rows(&room_id, &rows)
                            .map(|records| {
                                records.into_iter().map(|record| record.message).collect()
                            })
                            .map_err(history_failure)
                    },
                )?);
                Ok(None)
            }
            ChatAction::Edit { target, mut text } => {
                text.truncate(text.trim_end().len());
                if text.is_empty() {
                    return Err(ChatActionError::InvalidChange);
                }
                session.prepare_change(&self.history, &target, MessageOperation::Edit { text })?;
                Ok(None)
            }
            ChatAction::Delete(target) => {
                session.prepare_change(&self.history, &target, MessageOperation::Delete)?;
                Ok(None)
            }
            ChatAction::SetPin {
                scope,
                target,
                pinned,
            } => {
                if scope == PinScope::Shared && !room.can_manage_shared_pins {
                    return Err(ChatActionError::PinPermission);
                }
                let key = key(&target);
                if pinned && !session.index.row(&key).is_some_and(|row| !row.deleted) {
                    return Err(ChatActionError::Unavailable);
                }
                if scope == PinScope::Shared {
                    session
                        .connection
                        .commands()
                        .try_send(Command::SetSharedPin { key, pinned })
                        .map_err(ChatActionError::Queue)?;
                    return Ok(None);
                }
                set_personal_pin(
                    &self.paths.settings,
                    &mut self.settings,
                    &room.id,
                    key,
                    pinned,
                )?;
                if let Some(context) = &mut session.message_changes.context {
                    context.personal_pins.retain(|pin| pin != &target);
                    if pinned {
                        context.personal_pins.push(target.clone());
                    }
                }
                Ok(Some(ChatActionResult::PinChanged {
                    scope,
                    target,
                    pinned,
                }))
            }
            ChatAction::LoadPins(scope) => {
                let keys = match scope {
                    PinScope::Personal => self
                        .settings
                        .pinned_messages
                        .in_room(&room.id)
                        .map(|pin| &pin.key)
                        .collect(),
                    PinScope::Shared => session.shared_pins.iter().collect(),
                };
                let pins = session.load_pins(&self.history, &room.id, keys)?;
                Ok(Some(ChatActionResult::Pins { scope, pins }))
            }
        }
    }
}

impl Session {
    fn prepare_change(
        &mut self,
        history: &HistoryService,
        target: &MessageTarget,
        operation: MessageOperation,
    ) -> Result<(), ChatActionError> {
        let room = self.room.as_ref().ok_or(ChatActionError::NotConnected)?;
        if target.author_id != self.own_id {
            return Err(ChatActionError::InvalidChange);
        }
        if self.message_changes.pending.len() + self.message_changes.publications.len()
            >= MAX_PENDING_CHANGES
        {
            return Err(ChatActionError::Queue(QueueUnavailable::Full));
        }
        let target_key = key(target);
        let row = self
            .index
            .row(&target_key)
            .filter(|row| !row.deleted)
            .ok_or(ChatActionError::Unavailable)?;
        let mut current = history
            .timeline_rows(&room.id, std::slice::from_ref(row))
            .map_err(history_failure)?
            .into_iter()
            .map(|record| record.message)
            .find(|message| target_key.matches(message) && !message.is_deleted())
            .ok_or(ChatActionError::Unavailable)?;
        let change = crate::chat::revisions::new_message_change(&current, &self.own_id, operation)
            .and_then(|change| {
                change.apply_to(&self.own_id, &mut current)?;
                Ok(change)
            })
            .map_err(|error| {
                eprintln!("validate local message change: {error}");
                ChatActionError::InvalidChange
            })?;
        self.message_changes.pending.push_back(PendingChange {
            author: self.own_id.clone(),
            change,
            local: true,
        });
        Ok(())
    }

    pub(super) fn queue_change(&mut self, author: String, change: MessageChange) {
        self.message_changes
            .queue_remote(&self.index, author, change);
    }

    pub(super) fn poll_changes(
        &mut self,
        history: &HistoryService,
        output: &Output<RoomEvent>,
    ) -> Option<campfire_application::room::TextChannel> {
        self.poll_context(output);
        let mut deleted_channel = None;
        while let Some((local, event)) = self
            .message_changes
            .poll_save(&self.room.as_ref()?.id, history)
        {
            match event {
                SaveEvent::Saved(message) => {
                    deleted_channel = message.is_deleted().then_some(message.channel);
                    self.finish_change(output, *message, local);
                }
                SaveEvent::Unchanged => {
                    // A replay must not invalidate an open search or publish again.
                    // A local request still needs a terminal result for its editor.
                    if local {
                        output.send(RoomEvent::ChatAction(Ok(ChatActionResult::Changed)));
                    }
                }
                SaveEvent::Retrying => output.send(RoomEvent::Status(Notice::HistoryWritePending)),
                SaveEvent::Failed(error) => report_change_error(output, local, &error),
            }
        }
        self.publish_changes(output);
        deleted_channel
    }

    fn finish_change(&mut self, output: &Output<RoomEvent>, message: ChatMessage, local: bool) {
        self.timeline.message_changed(&message);
        if let Some(context) = &mut self.message_changes.context {
            let key = MessageKey::from(&message);
            if context.keys.contains(&key) {
                context.changed_messages.insert(key, message.clone());
            }
        }
        if message.is_deleted() {
            self.transfers.forget_message(&message);
            self.index.mark_deleted(&MessageKey::from(&message));
            if local {
                self.connection.revoke_uploads(&message.id);
            }
        }
        if local {
            match MessageChange::from_snapshot(&message) {
                Ok(Some(change)) => self.message_changes.publications.push_back(change),
                Ok(None) => output.send(RoomEvent::ChatAction(Err(ChatActionError::Persist))),
                Err(error) => report_change_error(output, local, error),
            }
        }
        output.send(RoomEvent::MessageChanged(self.message_view(message)));
    }

    fn publish_changes(&mut self, output: &Output<RoomEvent>) {
        while let Some(change) = self.message_changes.publications.front() {
            let result = self
                .connection
                .commands()
                .try_send_with(&mut || Command::ChangeMessage(change.clone()));
            if result == Err(QueueUnavailable::Full) {
                break;
            }
            self.message_changes.publications.pop_front();
            output.send(RoomEvent::ChatAction(
                result
                    .map(|()| ChatActionResult::Changed)
                    .map_err(ChatActionError::Queue),
            ));
        }
    }

    fn load_pins(
        &self,
        history: &HistoryService,
        room_id: &str,
        keys: Vec<&MessageKey>,
    ) -> Result<Vec<PinPreview>, ChatActionError> {
        let rows: Vec<_> = keys
            .iter()
            .filter_map(|key| self.index.row(key))
            .filter(|row| !row.deleted)
            .cloned()
            .collect();
        let records = if rows.is_empty() {
            Vec::new()
        } else {
            history
                .timeline_rows(room_id, &rows)
                .map_err(history_failure)?
        };
        let mut messages: HashMap<_, _> = records
            .into_iter()
            .map(|record| record.message)
            .filter(|message| !message.is_deleted())
            .map(|message| (MessageKey::from(&message), self.message_view(message)))
            .collect();
        Ok(keys
            .into_iter()
            .map(|key| PinPreview {
                target: target(key),
                message: messages.remove(key),
            })
            .collect())
    }

    fn poll_context(&mut self, output: &Output<RoomEvent>) {
        let Some(reading) = &self.message_changes.context else {
            return;
        };
        let result = match reading.receive.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(ChatActionError::Persist),
        };
        let reading = self
            .message_changes
            .context
            .take()
            .expect("context reader was present");
        let result = result.map(|messages| {
            let mut messages: HashMap<_, _> = messages
                .into_iter()
                .map(|message| (MessageKey::from(&message), message))
                .collect();
            messages.extend(reading.changed_messages);
            let references = reading
                .keys
                .iter()
                .map(|key| {
                    let message = messages
                        .remove(key)
                        .filter(|message| {
                            !message.is_deleted()
                                && self.index.row(key).is_some_and(|row| !row.deleted)
                        })
                        .map(|message| self.message_view(message));
                    PinPreview {
                        target: target(key),
                        message,
                    }
                })
                .collect();
            ChatContext {
                personal_pins: reading.personal_pins,
                references,
            }
        });
        output.send(RoomEvent::ChatAction(Ok(ChatActionResult::Context {
            ticket: reading.ticket,
            result,
        })));
    }
}

pub(super) fn target(key: &MessageKey) -> MessageTarget {
    MessageTarget {
        author_id: key.author().into(),
        message_id: key.id().into(),
    }
}

fn key(target: &MessageTarget) -> MessageKey {
    MessageKey::from_parts(&target.author_id, &target.message_id)
}

fn set_personal_pin(
    settings_dir: &Path,
    settings: &mut Settings,
    room_id: &str,
    key: MessageKey,
    pinned: bool,
) -> Result<(), ChatActionError> {
    if settings.pinned_messages.contains(room_id, &key) == pinned {
        return Ok(());
    }
    let previous = settings.pinned_messages.clone();
    settings
        .pinned_messages
        .set(room_id, key, pinned)
        .map_err(|error| history_failure(&error))?;
    match save_json_with_outcome(&settings_dir.join("settings.json"), settings) {
        Ok(JsonSaveOutcome::Saved) => Ok(()),
        Ok(JsonSaveOutcome::BackupRefreshFailed(error)) => {
            eprintln!("message pin backup: {error:#}");
            Ok(())
        }
        Err(error) => {
            settings.pinned_messages = previous;
            Err(history_failure(&error))
        }
    }
}

fn report_change_error(output: &Output<RoomEvent>, local: bool, error: impl std::fmt::Display) {
    let failure = history_failure(error);
    if local {
        output.send(RoomEvent::ChatAction(Err(failure)));
    } else {
        output.send(RoomEvent::Status(Notice::RevisionFailed));
    }
}

fn history_failure(error: impl std::fmt::Display) -> ChatActionError {
    eprintln!("room message operation: {error:#}");
    ChatActionError::Persist
}

#[cfg(feature = "test-support")]
pub(super) mod context_tests {
    use super::*;
    use std::time::{Duration, Instant};

    pub fn closing_a_room_finishes_accepted_message_changes() -> anyhow::Result<()> {
        use campfire_application::history::HistoryWriteState;
        let directory = campfire_infrastructure::storage::test_fixture_root()
            .join(campfire_infrastructure::random_id());
        std::fs::create_dir_all(&directory)?;
        let storage = campfire_networking::history::start(directory.clone());
        let history: HistoryService = storage.clone();
        let room = "d".repeat(64);
        let mut message: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": "test", "author": "author", "name": "Name", "timestamp": 1, "text": "first"
        }))?;
        storage.append(&room, &message, 1)?;
        let archive = RetiredHistory {
            index: storage.build_timeline(&room)?.index,
            ..Default::default()
        };
        let journal = directory.join(format!("{room}.jsonl"));
        let offline = directory.join("unavailable.jsonl");
        std::fs::rename(&journal, &offline)?;
        let mut changes = Changes::default();
        for operation in [
            MessageOperation::Edit {
                text: "second".into(),
            },
            MessageOperation::Delete,
        ] {
            let change = crate::chat::revisions::new_message_change(&message, "author", operation)?;
            change.apply_to("author", &mut message)?;
            changes.pending.push_back(PendingChange {
                change,
                author: "author".into(),
                local: false,
            });
        }
        // The edit is in flight. Its subsequent deletion is accepted but
        // still in the event bridge when the room is closed.
        let deletion = changes.pending.pop_back().unwrap();
        assert!(changes.poll_save(&room, &history).is_none());
        let mut retired = RetiredWrites::default();
        let (late, events) = mpsc::sync_channel(1);
        retired.retain(room.clone(), "self".into(), changes, archive, events);
        assert!(retired.wait_for("another").is_none());
        let reopening = retired.wait_for(&room).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut retrying = false;
        while !retrying {
            assert!(Instant::now() < deadline);
            retired.poll(&history, false, |event| {
                assert!(matches!(
                    event,
                    RoomEvent::Status(Notice::HistoryWritePending)
                ));
                retrying = true;
            });
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(history.write_state(), HistoryWriteState::Retrying);
        assert!(matches!(reopening.try_recv(), Err(TryRecvError::Empty)));
        late.send(Event::MessageChanged {
            author: deletion.author.clone(),
            change: deletion.change.clone(),
        })
        .ok()
        .unwrap();
        drop(late);
        retired.poll(&history, false, |_| {
            panic!("a retry must not report a terminal failure")
        });
        assert!(matches!(reopening.try_recv(), Err(TryRecvError::Empty)));
        std::fs::rename(&offline, &journal)?;
        while !retired.is_empty() {
            assert!(Instant::now() < deadline);
            retired.poll(&history, false, |_| {
                panic!("the journal is available again")
            });
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(matches!(
            reopening.try_recv(),
            Err(TryRecvError::Disconnected)
        ));
        let rows = storage.load(&room)?;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].message.is_deleted());
        assert!(rows[0].message.text.is_empty());
        assert_eq!(history.write_state(), HistoryWriteState::Idle);

        // A confirmed exit can still cancel a retry while the disk stays offline.
        std::fs::rename(&journal, &offline)?;
        let mut changes = Changes::default();
        changes.pending.push_back(deletion);
        retired.retain(
            room,
            "self".into(),
            changes,
            RetiredHistory::default(),
            mpsc::channel().1,
        );
        let mut notices = 0;
        while !retired.is_empty() {
            assert!(Instant::now() < deadline);
            retired.poll(&history, true, |event| {
                assert!(matches!(
                    event,
                    RoomEvent::Status(Notice::HistoryWritePending)
                ));
                notices += 1;
            });
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(notices, 1);
        assert_eq!(history.write_state(), HistoryWriteState::Idle);
        retiring_reactions_finish_before_reopening(&directory, &storage, &history)?;
        std::fs::remove_dir_all(directory)?;
        Ok(())
    }

    fn retiring_reactions_finish_before_reopening(
        directory: &Path,
        storage: &campfire_networking::history::HistoryStorage,
        history: &HistoryService,
    ) -> anyhow::Result<()> {
        use crate::chat::reactions::ReactionEmoji;
        let room = "e".repeat(64);
        let actor = campfire_networking::identity::peer_id(&[17; 32]).to_string();
        let original: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": "known", "author": actor, "name": "Name", "timestamp": 1, "text": "first"
        }))?;
        storage.append(&room, &original, 1)?;
        let mut closing = original.clone();
        closing.id = "removed-at-exit".into();
        storage.append(&room, &closing, 1)?;
        let mut archive = RetiredHistory {
            index: storage.build_timeline(&room)?.index,
            ..Default::default()
        };
        assert!(
            archive
                .reactions
                .load_for_room(history, &room, &archive.index)
                .is_none()
        );
        let mut late = original.clone();
        late.id = "later".into();
        storage.append(&room, &late, 2)?;
        let mut deleted = late.clone();
        deleted.id = "deleted".into();
        let change =
            crate::chat::revisions::new_message_change(&deleted, &actor, MessageOperation::Delete)?;
        change.apply_to(&actor, &mut deleted)?;
        storage.append(&room, &deleted, 3)?;
        let reaction = |message: &ChatMessage| Event::Reaction {
            actor: actor.clone(),
            change: ReactionChange {
                target: MessageKey::from(message),
                emoji: ReactionEmoji::Fire,
                enabled: true,
            },
        };
        let (sender, events) = mpsc::channel();
        for event in [
            reaction(&original),
            reaction(&original),
            reaction(&late),
            Event::Message(late.clone()),
            Event::Message(deleted.clone()),
            reaction(&deleted),
            reaction(&closing),
        ] {
            sender.send(event).ok().unwrap();
        }
        drop(sender);
        // A ready deletion must be observed before any tail reaction tries
        // to acquire the journal lock, even a reaction to a different message.
        struct CompletedDeletion {
            deleted: std::cell::Cell<Option<ChatMessage>>,
            journal: std::path::PathBuf,
        }

        impl MessageChangeJob for CompletedDeletion {
            type Event = SaveEvent;

            fn poll(&self) -> Option<SaveEvent> {
                assert!(!self.journal.exists());
                self.deleted
                    .take()
                    .map(|message| SaveEvent::Saved(Box::new(message)))
            }
        }

        crate::chat::revisions::new_message_change(&closing, &actor, MessageOperation::Delete)?
            .apply_to(&actor, &mut closing)?;
        let journal = directory.join("Reactions").join(format!("{room}.jsonl"));
        let changes = Changes {
            active: Some(ActiveChange {
                local: true,
                retrying: false,
                job: Box::new(CompletedDeletion {
                    deleted: std::cell::Cell::new(Some(closing.clone())),
                    journal: journal.clone(),
                }),
            }),
            ..Changes::default()
        };
        let mut retired = RetiredWrites::default();
        retired.retain(room.clone(), "self".into(), changes, archive, events);
        let reopening = retired.wait_for(&room).unwrap();
        retired.poll(history, false, |_| panic!("unexpected reaction error"));
        assert!(matches!(
            reopening.try_recv(),
            Err(TryRecvError::Disconnected)
        ));
        let book = storage.load_reactions_matching(&room, |_| true)?.book;
        for message in [&original, &late] {
            assert!(book.contains(&MessageKey::from(message), ReactionEmoji::Fire, &actor));
        }
        assert!(!book.contains(&MessageKey::from(&deleted), ReactionEmoji::Fire, &actor));
        assert!(!book.contains(&MessageKey::from(&closing), ReactionEmoji::Fire, &actor));
        assert_eq!(std::fs::read_to_string(journal)?.lines().count(), 2);
        Ok(())
    }

    pub fn a_blocked_context_read_never_blocks_its_caller_or_creates_parallel_readers() {
        let (started, running) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        let reading = ContextRead::start(1, Vec::new(), Vec::new(), move || {
            let _ = started.send(());
            let _ = wait.recv();
            Err(ChatActionError::Persist)
        })
        .unwrap();
        running.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(
            reading.receive.try_recv(),
            Err(TryRecvError::Empty)
        ));
        let additional = ContextRead::start(2, Vec::new(), Vec::new(), || {
            panic!("a second reader must not start")
        });
        assert!(matches!(
            additional,
            Err(ChatActionError::Queue(QueueUnavailable::Full))
        ));

        let before = Instant::now();
        drop(reading);
        assert!(
            before.elapsed() < Duration::from_secs(1),
            "changing rooms must not join an archive read"
        );
        assert!(
            CONTEXT_READING.load(Ordering::Acquire),
            "room replacement does not release a still-running read"
        );
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while CONTEXT_READING.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!CONTEXT_READING.load(Ordering::Acquire));
    }
}
