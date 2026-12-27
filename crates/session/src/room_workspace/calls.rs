use super::{Controller, Invite, RoomEvent, VoiceChannel, VoiceRequest};
use campfire_application::{
    calls::{EndReason, Error, Event, Incoming, MissedCall, Outgoing, Request, Snapshot, Source},
    contacts::ContactId,
    session::{QueueUnavailable, SessionId},
};
use campfire_domain::calls::{
    CallOutcome, CallSignal, CallTarget, CancelledIncomingCalls, IncomingCall, IncomingDecision,
    InvitationState, OutgoingCalls, missed::MissedReason,
};
use campfire_networking::{contacts, identity::EndpointId, room};
use std::{
    collections::{BTreeSet, VecDeque},
    time::{Duration, Instant},
};

const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(45);

#[cfg(all(feature = "test-support", target_os = "linux"))]
pub(super) mod tests;

#[derive(Default)]
pub(super) struct Calls {
    next_invitation: u64,
    incoming: Option<Invitation>,
    outgoing: OutgoingCalls,
    pending_room: Option<String>,
    joining: Option<Joining>,
    alone_since: Option<Instant>,
    recently_closed: CancelledIncomingCalls,
    online: BTreeSet<String>,
    pending_signals: VecDeque<PendingSignal>,
}

struct Invitation {
    display: Incoming,
    target: CallTarget,
    call_id: Option<String>,
    room_invite: Option<Invite>,
    deadline: Instant,
}

struct Joining {
    channel: VoiceChannel,
    recipients: Vec<(String, String)>,
    answer: Option<DeferredAnswer>,
    started: Instant,
}

struct DeferredAnswer {
    target: CallTarget,
    call_id: Option<String>,
}

struct PendingSignal {
    target: CallTarget,
    signal: CallSignal,
    session: Option<SessionId>,
    deadline: Instant,
}

impl Calls {
    pub(super) fn has_incoming(&self) -> bool {
        self.incoming.is_some()
    }
    pub(super) fn online(&self, contact: &str) -> bool {
        self.online.contains(contact)
    }

    pub(super) fn has_invitations(&self) -> bool {
        self.incoming.is_some()
            || self.pending_room.is_some()
            || self.joining.is_some()
            || self.outgoing.has_active()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            incoming: self.incoming.as_ref().map(|call| call.display.clone()),
            outgoing: self
                .outgoing
                .iter()
                .map(|(target, call)| Outgoing {
                    target: target.clone(),
                    call_id: call.call_id.clone(),
                    name: call.name.clone(),
                    phase: call.phase,
                })
                .collect(),
            preparing: self.pending_room.is_some() || self.joining.is_some(),
        }
    }
}

impl Controller {
    pub(super) fn apply_call(&mut self, request: Request) {
        let result = match request {
            Request::RingRoom { .. }
            | Request::CallContacts(_)
            | Request::CallFriend(_)
            | Request::Answer { accept: true, .. }
                if self.updates.installing() =>
            {
                Err(Error::Busy)
            }
            Request::RingRoom {
                session,
                channel,
                recipients,
                contacts,
            } => self.ring_room(session, channel, recipients, contacts),
            Request::CallContacts(contacts) => self.call_contacts(contacts),
            Request::CallFriend(contact) => self.call_friend(contact),
            Request::Answer { invitation, accept } => self.answer_call(invitation, accept),
            Request::Cancel { target, call_id } => {
                if self.matches_outgoing(&target, &call_id)
                    && let Some(signal) = self.calls.outgoing.cancel(&target)
                {
                    self.send_lifecycle_signal(target, signal);
                }
                Ok(())
            }
            Request::Dismiss { target, call_id } => {
                if self.matches_outgoing(&target, &call_id) {
                    self.calls.outgoing.dismiss(&target);
                }
                Ok(())
            }
            Request::End => {
                // End may follow a start, source change or monitor request
                // before the UI has received its first snapshot. An ordinary
                // room outlives the call, so release its media here.
                if let Some(session) = self.room.as_mut()
                    && let Some(room) = &session.room
                {
                    let identity = room.session_id;
                    if let Some(event) = session.sharing.stop_for_call_end() {
                        self.output.send(RoomEvent::ScreenShare {
                            session: identity,
                            event,
                        });
                    }
                    self.apply_screen_share(
                        identity,
                        campfire_application::screen_share::Request::StopMonitoring,
                    );
                }
                self.end_call();
                return;
            }
            Request::ReadMissed => {
                self.publish_missed_calls();
                return;
            }
            Request::Layout(request) => {
                self.apply_call_layout(request);
                return;
            }
        };
        self.publish_calls();
        if let Err(error) = result {
            self.output.send(RoomEvent::Call(Event::Failed(error)));
        }
    }

    fn ring_room(
        &mut self,
        identity: SessionId,
        channel: VoiceChannel,
        recipients: Option<BTreeSet<String>>,
        contacts: BTreeSet<ContactId>,
    ) -> Result<(), Error> {
        if self.calls.has_invitations() {
            return Err(Error::Busy);
        }
        let session = self
            .room
            .as_ref()
            .filter(|session| {
                session
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == identity)
            })
            .ok_or(Error::RoomUnavailable)?;
        let selected: BTreeSet<_> = session
            .members
            .iter()
            .filter_map(|member| {
                let peer = member.address.id.to_string();
                (peer != session.own_id
                    && !member.presence.voice
                    && !self.settings.blocks_room_peer(&peer)
                    && recipients
                        .as_ref()
                        .is_none_or(|selected| selected.contains(&peer)))
                .then_some(peer)
            })
            .collect();
        let mut friends = Vec::with_capacity(contacts.len());
        for contact in contacts {
            let (id, friend) = self.callable_contact(contact)?;
            if !session.private_call {
                friends.push((id, friend.name.clone()));
            }
        }
        if selected.is_empty() && friends.is_empty() && recipients.is_some() {
            return Err(Error::NoRecipients);
        }
        let invitation = if friends.is_empty() {
            None
        } else {
            Some(session.invite.clone().ok_or(Error::RoomUnavailable)?)
        };
        if let Some(session) = self.room.as_ref().filter(|_| !selected.is_empty()) {
            let call_id = campfire_infrastructure::random_id();
            session
                .connection
                .commands()
                .try_send(room::Command::Ring {
                    call_id: call_id.clone(),
                    recipients: Some(selected),
                    channel,
                })
                .map_err(Error::Queue)?;
            self.calls.pending_room = Some(call_id);
        }
        self.calls.outgoing = OutgoingCalls::default();
        self.apply_voice(VoiceRequest::Join(channel));
        if !self.joined_voice(channel) {
            // A delivery already accepted by the queue will be cancelled by its correlated event.
            self.calls.pending_room = None;
            return Err(Error::Connection);
        }
        if let Some(invite) = invitation {
            self.dial_contacts(&invite, channel, friends);
        }
        Ok(())
    }

    fn call_friend(&mut self, contact: ContactId) -> Result<(), Error> {
        if self.calls.has_invitations() {
            return Err(Error::Busy);
        }
        let friend = self
            .settings
            .friends
            .iter()
            .find(|friend| friend.address.id.as_bytes() == &contact)
            .filter(|friend| {
                self.settings
                    .accepts_contact(&friend.address.id.to_string())
            })
            .ok_or(Error::ContactUnavailable)?;
        let room_peer = friend.room_peer.clone();
        let Some(session) = self.room.as_ref().filter(|session| session.room.is_some()) else {
            return self.call_contacts([contact].into_iter().collect());
        };
        let member = session
            .members
            .iter()
            .find(|member| member.address.id.to_string() == room_peer);
        if let Some(channel) = member.and_then(|member| member.presence.voice_route().channel()) {
            self.apply_voice(VoiceRequest::Join(channel));
            return if self.joined_voice(channel) {
                Ok(())
            } else {
                Err(Error::Connection)
            };
        }
        let identity = session.connection.identity();
        let channel = self.voice_channel().unwrap_or_else(|| {
            session
                .room
                .as_ref()
                .and_then(|room| self.settings.selected_voice_channels.get(&room.id).copied())
                .unwrap_or(VoiceChannel::General)
        });
        if member.is_some() {
            self.ring_room(
                identity,
                channel,
                Some([room_peer].into_iter().collect()),
                BTreeSet::new(),
            )
        } else if !session.private_call {
            self.ring_room(
                identity,
                channel,
                Some(BTreeSet::new()),
                [contact].into_iter().collect(),
            )
        } else {
            self.call_contacts([contact].into_iter().collect())
        }
    }

    fn call_contacts(&mut self, contacts: BTreeSet<ContactId>) -> Result<(), Error> {
        if self.calls.has_invitations() {
            return Err(Error::Busy);
        }
        if contacts.is_empty() {
            return Err(Error::NoRecipients);
        }
        let mut allowed = BTreeSet::new();
        let mut targets = Vec::with_capacity(contacts.len());
        for contact in contacts {
            let (key, friend) = self.callable_contact(contact)?;
            allowed.insert(
                friend
                    .room_peer
                    .parse()
                    .map_err(|_| Error::ContactUnavailable)?,
            );
            targets.push((key, friend.name.clone()));
        }
        self.cancel_calls();
        self.open_session(None, None, Some(allowed), None);
        self.calls.joining = Some(Joining {
            channel: VoiceChannel::General,
            recipients: targets,
            answer: None,
            started: Instant::now(),
        });
        Ok(())
    }

    fn callable_contact(
        &self,
        contact: ContactId,
    ) -> Result<(String, &campfire_networking::contact_model::Friend), Error> {
        let id = EndpointId::from_bytes(&contact).map_err(|_| Error::ContactUnavailable)?;
        let key = id.to_string();
        let friend = self
            .settings
            .friends
            .iter()
            .find(|friend| friend.address.id == id)
            .filter(|_| self.settings.accepts_contact(&key) && self.calls.online.contains(&key))
            .ok_or(Error::ContactUnavailable)?;
        Ok((key, friend))
    }

    pub(super) fn contact_call_presence(&mut self, identity: &str, online: bool) {
        if online {
            self.calls.online.insert(identity.into());
        } else if self.calls.online.remove(identity) {
            self.disconnected_caller(&CallTarget::Contact(identity.into()));
        }
    }

    fn disconnected_caller(&mut self, target: &CallTarget) {
        if self
            .calls
            .incoming
            .as_ref()
            .is_some_and(|call| &call.target == target)
            && let Some(call) = self.calls.incoming.take()
        {
            self.stop_call_ringtone();
            self.record_missed(&call, MissedReason::Disconnected);
            self.remember_closed_call(&call);
            self.publish_calls();
        }
    }

    pub(super) fn call_members_changed(&mut self) {
        if let Some(Invitation {
            target: CallTarget::RoomPeer(peer),
            ..
        }) = &self.calls.incoming
            && self.room.as_ref().is_none_or(|session| {
                !session
                    .members
                    .iter()
                    .any(|member| member.address.id.to_string() == *peer)
            })
        {
            self.disconnected_caller(&CallTarget::RoomPeer(peer.clone()));
        }
    }

    pub(super) fn receive_call(
        &mut self,
        target: CallTarget,
        name: String,
        call_id: Option<String>,
        room_invite: Option<Invite>,
        channel: VoiceChannel,
    ) {
        let now = Instant::now();
        let blocked = match &target {
            CallTarget::Contact(contact) => !self.settings.accepts_contact(contact),
            CallTarget::RoomPeer(peer) => self.settings.blocks_room_peer(peer),
        };
        if blocked
            || call_id.as_ref().is_some_and(|id| {
                self.settings.missed_calls.contains(&target, id)
                    || self.calls.recently_closed.contains(&target, id, now)
            })
        {
            return;
        }
        let current_room = self.room.as_ref().and_then(|session| session.room.as_ref());
        let same_room = room_invite
            .as_ref()
            .is_none_or(|invite| current_room.is_some_and(|room| room.id == invite.room_id()));
        let private_call = room_invite.as_ref().is_some_and(Invite::is_private_call);
        let decision = IncomingCall {
            channel,
            same_room,
            private_call,
        }
        .decide(self.voice_channel(), || {
            if self
                .calls
                .incoming
                .as_ref()
                .is_some_and(|call| call.target == target && call.call_id == call_id)
            {
                InvitationState::Duplicate
            } else if self.calls.has_invitations() {
                InvitationState::Busy
            } else {
                InvitationState::Idle
            }
        });
        let replaces_voice = match decision {
            IncomingDecision::Accept => {
                let _ = self.send_outcome(&target, call_id, CallOutcome::Accepted);
                return;
            }
            IncomingDecision::IgnoreDuplicate => return,
            IncomingDecision::Busy => {
                let _ = self.send_outcome(&target, call_id, CallOutcome::Busy);
                return;
            }
            IncomingDecision::Open { replaces_voice } => replaces_voice,
        };
        self.stop_call_ringtone();
        self.notify_incoming_call(&target, &name);
        self.calls.next_invitation = self.calls.next_invitation.wrapping_add(1);
        self.calls.incoming = Some(Invitation {
            display: Incoming {
                invitation: self.calls.next_invitation,
                name,
                channel,
                room_name: room_invite
                    .as_ref()
                    .filter(|invite| !invite.is_private_call())
                    .map(|invite| invite.name.clone()),
                private_call,
                replaces_voice,
            },
            target,
            call_id,
            room_invite,
            deadline: now + ANSWER_TIMEOUT,
        });
        self.publish_calls();
    }

    fn answer_call(&mut self, token: u64, accepted: bool) -> Result<(), Error> {
        let Some(call) = self
            .calls
            .incoming
            .as_ref()
            .filter(|call| call.display.invitation == token)
        else {
            return Ok(());
        };
        if Instant::now() >= call.deadline {
            return Ok(());
        }
        if !accepted {
            self.send_outcome(&call.target, call.call_id.clone(), CallOutcome::Declined)
                .map_err(Error::Queue)?;
        }
        let Some(call) = self.calls.incoming.take() else {
            return Ok(());
        };
        self.stop_call_ringtone();
        self.remember_closed_call(&call);
        if !accepted {
            return Ok(());
        }
        let channel = call.display.channel;
        let current = self.room.as_ref().and_then(|session| session.room.as_ref());
        if let Some(invite) = call.room_invite.as_ref()
            && current.is_none_or(|room| room.id != invite.room_id())
        {
            self.open_session(call.room_invite, None, None, None);
            self.calls.joining = Some(Joining {
                channel,
                recipients: Vec::new(),
                answer: Some(DeferredAnswer {
                    target: call.target,
                    call_id: call.call_id,
                }),
                started: Instant::now(),
            });
            return Ok(());
        } else {
            self.apply_voice(VoiceRequest::Join(channel));
            if !self.joined_voice(channel) {
                let _ = self.send_outcome(&call.target, call.call_id, CallOutcome::Declined);
                return Err(Error::Connection);
            }
        }
        self.finish_deferred_answer(
            Some(DeferredAnswer {
                target: call.target,
                call_id: call.call_id,
            }),
            CallOutcome::Accepted,
        );
        Ok(())
    }

    pub(super) fn call_answered(
        &mut self,
        target: CallTarget,
        signal: Option<CallSignal>,
        accepted: bool,
    ) {
        if let Some(signal) = &signal
            && matches!(
                signal.outcome,
                CallOutcome::Cancelled | CallOutcome::Expired
            )
        {
            self.calls.recently_closed.remember(
                target.clone(),
                signal.call_id.clone(),
                Instant::now(),
            );
            if self
                .calls
                .joining
                .as_ref()
                .and_then(|joining| joining.answer.as_ref())
                .is_some_and(|answer| {
                    answer.target == target && answer.call_id.as_deref() == Some(&signal.call_id)
                })
            {
                self.calls.joining = None;
                self.end_call();
                let reason = if signal.outcome == CallOutcome::Expired {
                    EndReason::TimedOut
                } else {
                    EndReason::Cancelled
                };
                self.output.send(RoomEvent::Call(Event::Ended(reason)));
            }
            if self.calls.incoming.as_ref().is_some_and(|call| {
                call.target == target && call.call_id.as_deref() == Some(&signal.call_id)
            }) && let Some(call) = self.calls.incoming.take()
            {
                self.stop_call_ringtone();
                let reason = if signal.outcome == CallOutcome::Expired {
                    MissedReason::Expired
                } else {
                    MissedReason::CallerEnded
                };
                self.record_missed(&call, reason);
            }
        }
        self.calls
            .outgoing
            .answer(&target, signal.as_ref(), accepted, Instant::now);
        self.publish_calls();
    }

    pub(super) fn contact_call_delivered(&mut self, id: String, call_id: &str, structured: bool) {
        let target = CallTarget::Contact(id);
        if let Some(signal) = self.calls.outgoing.delivered(&target, call_id, structured) {
            self.send_lifecycle_signal(target, signal);
        }
        self.publish_calls();
    }

    pub(super) fn contact_call_failed(&mut self, id: String, call_id: &str) {
        self.calls
            .outgoing
            .failed(&CallTarget::Contact(id), call_id);
        self.publish_calls();
    }

    pub(super) fn room_call_delivered(&mut self, call_id: String, recipients: Vec<room::Member>) {
        let preparing = self.calls.pending_room.as_deref() == Some(&call_id);
        if preparing {
            self.calls.pending_room = None;
        }
        let empty = recipients.is_empty();
        for member in recipients {
            let target = CallTarget::RoomPeer(member.address.id.to_string());
            if preparing {
                self.calls.outgoing.start(
                    target.clone(),
                    member.name,
                    call_id.clone(),
                    Instant::now(),
                    Some(member.structured_calls),
                );
            }
            if let Some(signal) =
                self.calls
                    .outgoing
                    .delivered(&target, &call_id, member.structured_calls)
            {
                self.send_lifecycle_signal(target, signal);
            }
        }
        self.publish_calls();
        if preparing && empty {
            self.output
                .send(RoomEvent::Call(Event::Failed(Error::NoRecipients)));
        }
    }

    fn matches_outgoing(&self, target: &CallTarget, call_id: &str) -> bool {
        self.calls
            .outgoing
            .get(target)
            .is_some_and(|call| call.call_id == call_id)
    }

    fn send_lifecycle_signal(&mut self, target: CallTarget, signal: CallSignal) {
        if self.send_outcome(&target, Some(signal.call_id.clone()), signal.outcome)
            == Err(QueueUnavailable::Full)
        {
            if self
                .calls
                .pending_signals
                .iter()
                .any(|pending| pending.target == target && pending.signal.call_id == signal.call_id)
            {
                return;
            }
            let session = self
                .room
                .as_ref()
                .and_then(|session| session.room.as_ref())
                .map(|room| room.session_id);
            self.calls.pending_signals.push_back(PendingSignal {
                target,
                signal,
                session,
                deadline: Instant::now() + ANSWER_TIMEOUT,
            });
        }
    }

    fn retry_lifecycle_signals(&mut self, now: Instant) {
        let count = self.calls.pending_signals.len().min(super::EVENTS_PER_TICK);
        for _ in 0..count {
            let Some(pending) = self.calls.pending_signals.pop_front() else {
                break;
            };
            let session = self
                .room
                .as_ref()
                .and_then(|session| session.room.as_ref())
                .map(|room| room.session_id);
            if now >= pending.deadline
                || (matches!(pending.target, CallTarget::RoomPeer(_)) && pending.session != session)
            {
                continue;
            }
            if self.send_outcome(
                &pending.target,
                Some(pending.signal.call_id.clone()),
                pending.signal.outcome,
            ) == Err(QueueUnavailable::Full)
            {
                self.calls.pending_signals.push_back(pending);
            }
        }
    }

    fn finish_deferred_answer(&mut self, answer: Option<DeferredAnswer>, outcome: CallOutcome) {
        if let Some(answer) = answer {
            if let Some(call_id) = answer.call_id {
                self.send_lifecycle_signal(answer.target, CallSignal { call_id, outcome });
            } else {
                let _ = self.send_outcome(&answer.target, None, outcome);
            }
        }
    }

    fn send_outcome(
        &self,
        target: &CallTarget,
        call_id: Option<String>,
        outcome: CallOutcome,
    ) -> Result<(), QueueUnavailable> {
        let signal = call_id.map(|call_id| CallSignal { call_id, outcome });
        match target {
            CallTarget::Contact(id) => {
                self.contacts
                    .commands()
                    .try_send(contacts::Command::Answer {
                        friend: id.clone(),
                        accepted: outcome == CallOutcome::Accepted,
                        signal,
                    })
            }
            CallTarget::RoomPeer(peer) => match (self.room.as_ref(), signal) {
                (Some(session), Some(signal)) => {
                    session
                        .connection
                        .commands()
                        .try_send(room::Command::CallSignal {
                            peer: peer.clone(),
                            signal,
                        })
                }
                _ => Ok(()),
            },
        }
    }

    fn voice_active(&self) -> bool {
        self.voice_channel().is_some()
    }

    fn joined_voice(&self, channel: VoiceChannel) -> bool {
        self.voice_channel() == Some(channel)
    }

    fn voice_channel(&self) -> Option<VoiceChannel> {
        self.room
            .as_ref()
            .and_then(|session| session.voice.state().channel)
    }

    fn publish_calls(&self) {
        self.output
            .send(RoomEvent::Call(Event::Changed(self.calls.snapshot())));
    }

    pub(super) fn cancel_calls(&mut self) {
        if self.calls.has_invitations() || !self.calls.outgoing.is_empty() {
            for (target, signal) in self.calls.outgoing.cancel_all() {
                self.send_lifecycle_signal(target, signal);
            }
            if let Some(call) = self.calls.incoming.take() {
                self.stop_call_ringtone();
                self.remember_closed_call(&call);
                let _ = self.send_outcome(&call.target, call.call_id, CallOutcome::Declined);
            }
            self.calls.pending_room = None;
            let answer = self.calls.joining.take().and_then(|joining| joining.answer);
            self.finish_deferred_answer(answer, CallOutcome::Declined);
            self.publish_calls();
        }
        self.calls.alone_since = None;
    }

    fn end_call(&mut self) {
        self.cancel_calls();
        if self
            .room
            .as_ref()
            .is_some_and(|session| session.private_call)
        {
            self.retire_room();
            self.send_management_snapshot();
            self.output.send(RoomEvent::Left);
        } else if self.voice_active() {
            self.apply_voice(VoiceRequest::Leave);
        }
    }

    pub(super) fn poll_calls(&mut self) {
        let now = Instant::now();
        self.retry_lifecycle_signals(now);
        if self
            .calls
            .incoming
            .as_ref()
            .is_some_and(|call| now >= call.deadline)
            && let Some(call) = self.calls.incoming.take()
        {
            self.stop_call_ringtone();
            self.record_missed(&call, MissedReason::Expired);
            self.remember_closed_call(&call);
            let _ = self.send_outcome(&call.target, call.call_id, CallOutcome::Expired);
            self.publish_calls();
        }
        self.poll_call_ringtone(self.calls.incoming.is_some(), now);
        if self
            .calls
            .outgoing
            .next_deadline()
            .is_some_and(|deadline| now >= deadline)
        {
            for (target, signal) in self.calls.outgoing.expire(now) {
                self.send_lifecycle_signal(target, signal);
            }
            self.publish_calls();
        }
        if let Some(joining) = &self.calls.joining {
            if self.room.is_none() || now.duration_since(joining.started) >= CONNECTION_TIMEOUT {
                self.end_call();
                self.output
                    .send(RoomEvent::Call(Event::Ended(EndReason::TimedOut)));
                return;
            }
            let ready = self.room.as_ref().is_some_and(|session| {
                session.invite.is_some()
                    && (joining.recipients.is_empty() || !session.mapping_pending)
            });
            if ready && let Some(joining) = self.calls.joining.take() {
                self.join_call(joining);
            }
        }
        if let Some(session) = self
            .room
            .as_ref()
            .filter(|session| session.private_call && session.room.is_some())
        {
            if session
                .members
                .iter()
                .any(|member| member.address.id.to_string() != session.own_id)
            {
                self.calls.alone_since = None;
            } else if self.calls.joining.is_none() {
                let end = self.calls.outgoing.private_call_end_reason().or_else(|| {
                    (now.duration_since(*self.calls.alone_since.get_or_insert(now))
                        >= ANSWER_TIMEOUT)
                        .then_some(EndReason::Alone)
                });
                if let Some(reason) = end {
                    self.end_call();
                    self.output.send(RoomEvent::Call(Event::Ended(reason)));
                }
            }
        }
    }

    fn join_call(&mut self, joining: Joining) {
        self.apply_voice(VoiceRequest::Join(joining.channel));
        if !self.joined_voice(joining.channel) {
            self.finish_deferred_answer(joining.answer, CallOutcome::Declined);
            self.end_call();
            self.output
                .send(RoomEvent::Call(Event::Failed(Error::Connection)));
            return;
        }
        if let Some(invite) = self
            .room
            .as_ref()
            .and_then(|session| session.invite.clone())
        {
            self.dial_contacts(&invite, joining.channel, joining.recipients);
        }
        self.finish_deferred_answer(joining.answer, CallOutcome::Accepted);
        self.publish_calls();
    }

    fn dial_contacts(
        &mut self,
        invite: &Invite,
        channel: VoiceChannel,
        recipients: Vec<(String, String)>,
    ) {
        for (id, name) in recipients {
            let target = CallTarget::Contact(id.clone());
            let call_id = campfire_infrastructure::random_id();
            if self.calls.outgoing.start(
                target.clone(),
                name,
                call_id.clone(),
                Instant::now(),
                None,
            ) && self
                .contacts
                .commands()
                .try_send(contacts::Command::Call {
                    friend: id,
                    invite: Box::new(invite.clone()),
                    channel,
                    call_id: Some(call_id.clone()),
                })
                .is_err()
            {
                self.calls.outgoing.failed(&target, &call_id);
            }
        }
    }

    fn remember_closed_call(&mut self, call: &Invitation) {
        if let Some(call_id) = call.call_id.clone() {
            self.calls
                .recently_closed
                .remember(call.target.clone(), call_id, Instant::now());
        }
    }

    fn record_missed(&mut self, call: &Invitation, reason: MissedReason) {
        if self.settings.missed_calls.record(
            &call.target,
            call.call_id.as_deref(),
            &call.display.name,
            crate::clock::timestamp(),
            reason,
        ) {
            if let Err(error) = crate::profile_settings::save(&self.paths.settings, &self.settings)
            {
                eprintln!("missed call history: {error:#}");
            }
            self.publish_missed_calls();
        }
    }

    fn publish_missed_calls(&self) {
        let calls = self
            .settings
            .missed_calls
            .iter()
            .map(|call| MissedCall {
                name: call.name.clone(),
                timestamp: call.timestamp,
                reason: call.reason,
                source: match call.target() {
                    CallTarget::Contact(_) => Source::Contact,
                    CallTarget::RoomPeer(_) => Source::Room,
                },
            })
            .collect();
        self.output.send(RoomEvent::Call(Event::Missed(calls)));
    }
}
