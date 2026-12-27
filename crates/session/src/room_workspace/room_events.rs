use super::{
    Controller, EVENTS_PER_TICK, RememberedInvitation, Session, chat_actions, notifications,
    remember_invitation, screen_share, unread,
};
use crate::{chat::MessageKey, chat::revisions::MessageChange, profile_settings::Settings};
use campfire_application::{
    chat::room_actions::ChatActionError, chat::room_actions::ChatActionResult,
    chat::room_actions::PinScope, room::RoomError, room::RoomEvent, room::RoomInfo,
    room::notice::Notice, room::notice::Operation,
};
use campfire_networking::{room::Command, room::Event, room::InvitationLifetime, room::Presence};
use std::sync::mpsc::TryRecvError;

impl Controller {
    pub(super) fn poll_room(&mut self) {
        for _ in 0..EVENTS_PER_TICK {
            let Some(session) = &mut self.room else {
                return;
            };
            // An event can carry one revision, including a replayed snapshot.
            // Leave it in the bounded transport queue while storage catches up.
            // Voice, video and the active write are still polled below.
            let event = match session
                .connection
                .try_room_event(|| self.history_activity.set_processing(true))
            {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let error = session
                        .terminal_failure
                        .take()
                        .map_or(RoomError::Disconnected, RoomError::ConnectionFailed);
                    self.cancel_calls();
                    self.cancel_share_preview();
                    self.retire_room();
                    self.send_management_snapshot();
                    self.output.send(RoomEvent::Closed(error));
                    return;
                }
            };
            match event {
                Event::AccessRevoked => {
                    if session.room.as_ref().is_some_and(|room| {
                        self.settings.pending_room_admission.as_ref() == Some(&room.id)
                    }) {
                        self.clear_pending_admission();
                    }
                    self.cancel_calls();
                    self.cancel_share_preview();
                    self.retire_room();
                    self.send_management_snapshot();
                    self.output
                        .send(RoomEvent::Closed(RoomError::AccessRevoked));
                    return;
                }
                event => self.apply_event(event),
            }
            if let Some(channel) = self
                .room
                .as_mut()
                .filter(|session| session.room.is_some())
                .and_then(|session| session.resume_voice.take())
            {
                self.apply_voice(campfire_application::room::VoiceRequest::Join(channel));
            }
        }
        self.poll_friend_requests();
        let activity = self.public_game();
        if let Some(session) = &mut self.room {
            session.flush_admissions();
            session.flush_avatars(&self.settings);
            if let Some(error) = session.voice.poll(
                &session.connection,
                &session.members,
                &session.own_id,
                &self.settings,
                *self.focused_talk.borrow() == Some(self.settings.talk_shortcut),
            ) {
                eprintln!("voice stream: {error}");
                self.output.send(RoomEvent::VoiceFailed {
                    state: session.voice.state(),
                    error: RoomError::Voice(campfire_application::room::VoiceError::Stream),
                });
            }
            let identity = session.connection.identity();
            session.sharing.poll(
                &session.connection,
                &session.members,
                &mut session.voice,
                &session.own_id,
                &self.settings,
                |event| {
                    self.output.send(RoomEvent::ScreenShare {
                        session: identity,
                        event,
                    });
                },
            );
            if let Some(preferences) = session.sharing.take_applied_preferences()
                && let Err(error) = screen_share::remember_preferences(
                    &mut self.settings,
                    &self.paths.settings,
                    preferences,
                )
            {
                self.output.send(RoomEvent::ScreenShare {
                    session: identity,
                    event: campfire_application::screen_share::Event::Failed(error),
                });
            }
            session.publish_presence(&self.settings, activity.as_deref());
            session.publish_quality(&self.output);
            if let Some(channel) = session.poll_changes(&self.history, &self.output)
                && let Some(room) = session.room.as_ref().filter(|room| !room.private_call)
                && session.history_available
                && self.settings.read_markers.count(&channel.scope(&room.id)) > 0
                && unread::reconcile_channel(&mut self.settings, session, &room.id, channel)
            {
                unread::schedule(&mut self.unread_pending);
                self.output.send(RoomEvent::Unread(unread::snapshot(
                    &self.settings,
                    &room.id,
                )));
            }
            // Drain control events even when edits are backlogged. Only
            // already-admitted events from the bounded queues may follow.
            session
                .connection
                .set_edits_full(!session.message_changes.has_capacity());
            session.transfers.poll(&self.output);
            if !self.updates.installing() {
                session.start_next_image(&self.attachment_files, &self.output);
            }
        }
    }

    fn apply_event(&mut self, event: Event) {
        let policy_changed = matches!(
            &event,
            Event::Ready { .. }
                | Event::InvitationUpdated(_)
                | Event::MemberAccess(_)
                | Event::AdmissionDelegations(_)
                | Event::RouterMapping(_)
        );
        let Some(session) = &mut self.room else {
            return;
        };
        match event {
            Event::MemberAccess(decisions) => {
                session.policy.revoked = decisions
                    .iter()
                    .filter_map(|decision| decision.revoked_member())
                    .collect();
            }
            Event::AdmissionDelegations(decisions) => {
                session.policy.organizers = decisions
                    .iter()
                    .map(|decision| decision.organizer())
                    .collect();
            }
            Event::Ready { mut invite, own_id } => {
                if let Some(address) = &self.contact_address {
                    session.connection.publish_contact(address.clone());
                }
                session.own_id = own_id;
                if let Some(name) = session.name.take() {
                    invite.name = name;
                }
                let id = invite.room_id();
                if !session.private_call
                    && invite.host.id.to_string() == session.own_id
                    && self.settings.pending_room_admission.as_ref() == Some(&id)
                {
                    self.settings.pending_room_admission = None;
                }
                let can_manage_shared_pins =
                    !session.private_call && invite.host.id.to_string() == session.own_id;
                session.publish_invitation =
                    can_manage_shared_pins && !invite.validity.automatic_admission();
                let save = if session.private_call {
                    RememberedInvitation {
                        code: None,
                        error: None,
                    }
                } else {
                    remember_invitation(&self.paths, &mut self.settings, &invite)
                };
                session.invite = Some(invite.clone());
                let room = RoomInfo {
                    id: id.clone(),
                    session_id: session.connection.identity(),
                    can_manage_shared_pins,
                    private_call: session.private_call,
                    call_layout: self
                        .settings
                        .call_layouts
                        .get(&id)
                        .filter(|_| !session.private_call)
                        .cloned()
                        .unwrap_or_default(),
                    selected_voice_channel: self
                        .settings
                        .selected_voice_channels
                        .get(&id)
                        .filter(|_| !session.private_call)
                        .copied()
                        .unwrap_or_default(),
                    title: invite.name,
                    invitation: if session.publish_invitation {
                        None
                    } else {
                        save.code
                    },
                };
                let snapshot = session.connection.take_initial_history(&id);
                let (records, history_error) = match snapshot {
                    Some(Ok(startup)) => {
                        session.index = startup.index;
                        (startup.recent, None)
                    }
                    Some(Err(error)) => {
                        eprintln!("room history: {error:#}");
                        (Default::default(), Some(Notice::HistoryReadFailed))
                    }
                    None => (Default::default(), None),
                };
                let reaction_notice = session.load_reactions(&self.history, &id);
                session.history_available = history_error.is_none();
                if !session.private_call && session.history_available {
                    if unread::reconcile(&mut self.settings, session, &id) {
                        unread::schedule(&mut self.unread_pending);
                    }
                    self.output
                        .send(RoomEvent::Unread(unread::snapshot(&self.settings, &id)));
                }
                let history = records
                    .into_iter()
                    .flatten()
                    .map(|record| session.message_view(record.message))
                    .collect();
                session.opening_room_id = None;
                session.room = Some(room.clone());
                session.room_name_pending = true;
                let selected = self
                    .settings
                    .selected_text_channels
                    .get(&id)
                    .copied()
                    .unwrap_or_default();
                let drafts = self.settings.drafts.restore_room(&id, selected);
                self.output.send(RoomEvent::Opened {
                    room,
                    history,
                    drafts,
                });
                if let Some(notice) = reaction_notice {
                    self.output.send(notice);
                }
                if let Some(error) = save.error.or(history_error) {
                    self.output.send(RoomEvent::Status(error));
                }
            }
            Event::InvitationUpdated(mut invite) => {
                if session.private_call {
                    return;
                }
                let Some(room) = session
                    .room
                    .as_mut()
                    .filter(|room| room.id == invite.room_id())
                else {
                    return;
                };
                invite.name.clone_from(&room.title);
                session.invite = Some(invite.clone());
                let save = remember_invitation(&self.paths, &mut self.settings, &invite);
                if let Some(code) = save.code {
                    room.invitation = Some(code.clone());
                    self.output.send(RoomEvent::Invitation(code));
                }
                if let Some(error) = save.error {
                    self.output.send(RoomEvent::Status(error));
                }
            }
            Event::AdmissionRequested { id, .. } => {
                session.connection.queue_automatic_admission(id)
            }
            Event::AdmissionFinished(id) => session.connection.finish_admission(&id),
            Event::FileOfferFinished { success } => {
                session.transfers.offer_finished(success, &self.output)
            }
            // The notification may arrive after poll has completed this download
            // and verification has started for the same ID. Only the progress
            // belonging to the current operation can finish it.
            Event::FileSaved { .. } => session.transfers.poll(&self.output),
            Event::FileVerified { id, result } => {
                session
                    .transfers
                    .verified(&id, result.is_ok(), &self.output)
            }
            Event::SharedPins(mut pins) => {
                pins.retain(|pin| pin.pinned);
                pins.sort_unstable_by(|left, right| {
                    right
                        .issued_at
                        .cmp(&left.issued_at)
                        .then_with(|| left.key.cmp(&right.key))
                });
                session.shared_pins = pins.into_iter().map(|pin| pin.key).collect();
                self.output.send(RoomEvent::SharedPins(
                    session
                        .shared_pins
                        .iter()
                        .map(chat_actions::target)
                        .collect(),
                ));
            }
            Event::SharedPinApplied {
                key,
                pinned,
                success,
            } => {
                let result = if success {
                    Ok(ChatActionResult::PinChanged {
                        scope: PinScope::Shared,
                        target: chat_actions::target(&key),
                        pinned,
                    })
                } else {
                    Err(ChatActionError::Persist)
                };
                self.output.send(RoomEvent::ChatAction(result));
            }
            Event::ConnectionStatus(status) => session.sharing.set_connections(status),
            Event::Members(members) => {
                let identity = session.connection.identity();
                session.sharing.reconcile_remote_monitors(
                    &session.connection,
                    &members,
                    &mut session.voice,
                    |event| {
                        self.output.send(RoomEvent::ScreenShare {
                            session: identity,
                            event,
                        })
                    },
                );
                if members.len() > 1
                    && session.room.as_ref().is_some_and(|room| {
                        !room.private_call
                            && self.settings.pending_room_admission.as_ref() == Some(&room.id)
                    })
                {
                    self.clear_pending_admission();
                }
                self.update_friend_members(members);
                self.call_members_changed();
            }
            Event::Avatar { peer, avatar } => {
                if session.avatars.receive(&peer, avatar.clone()) {
                    // Room and contact endpoints have different identities. Only
                    // cache images for an already established friend binding.
                    if let Some(friend) = self.settings.friends.iter().find(|friend| {
                        friend.room_peer == peer
                            || session.members.iter().any(|member| {
                                member.address.id.to_string() == peer
                                    && member
                                        .contact
                                        .as_ref()
                                        .is_some_and(|contact| contact.id == friend.address.id)
                            })
                    }) {
                        self.friend_avatars.remember(friend.address.id, avatar);
                        self.send_contacts_snapshot();
                    }
                    self.send_room_participants();
                }
            }
            Event::FriendRequest { peer, profile } => self.receive_friend_request(peer, profile),
            Event::FriendAccepted {
                peer,
                request_token,
                profile,
            } => {
                self.receive_friend_acceptance(&peer, &request_token, profile);
            }
            Event::FriendDeclined {
                peer,
                request_token,
            } => self.receive_friend_decision(&peer, &request_token, false),
            Event::FriendCancelled {
                peer,
                request_token,
            } => self.receive_friend_decision(&peer, &request_token, true),
            Event::FriendDecisionAck {
                peer,
                request_token,
            } => self.receive_friend_ack(&peer, &request_token),
            Event::Ring {
                peer,
                name,
                call_id,
                channel,
            } => self.receive_call(
                campfire_domain::calls::CallTarget::RoomPeer(peer),
                name,
                call_id,
                None,
                channel,
            ),
            Event::OutgoingRoomCall { call_id, targets } => {
                self.room_call_delivered(call_id, targets)
            }
            Event::CallAnswered { peer, signal } => self.call_answered(
                campfire_domain::calls::CallTarget::RoomPeer(peer),
                Some(signal),
                false,
            ),
            Event::RouterMapping(status) => {
                session.mapping_pending = matches!(
                    status,
                    campfire_networking::room::PortMappingStatus::Pending
                )
            }
            Event::Message(message) => {
                // The event bridge has now handed this exact message to the
                // journal or its retry queue. A successful try_send alone does
                // not mean the network worker ever processed the command.
                let accepted = message.author == session.own_id
                    && session.pending_send.as_ref() == Some(&message.id);
                let target = MessageKey::from(&message);
                let location = session.connection.take_history_location(&target);
                let received_at = location.map_or_else(crate::clock::timestamp, |(_, at)| at);
                if session.index.add(
                    &message,
                    location.and_then(|(offset, _)| offset),
                    received_at,
                ) {
                    if let Some(room) = session.room.as_ref().filter(|room| !room.private_call)
                        && self.settings.read_markers.receive(
                            &message.channel.scope(&room.id),
                            &message,
                            &session.own_id,
                        )
                    {
                        unread::schedule(&mut self.unread_pending);
                        self.output.send(RoomEvent::Unread(unread::snapshot(
                            &self.settings,
                            &room.id,
                        )));
                    }
                    session.transfers.enqueue_images(&message, &session.own_id);
                    let attention = notifications::message_attention(
                        &*self.copy,
                        &self.settings,
                        &session.own_id,
                        &message,
                        || {
                            session
                                .members
                                .iter()
                                .map(|member| (member.address.id.to_string(), member.name.clone()))
                                .collect()
                        },
                        || {
                            message
                                .author
                                .parse()
                                .ok()
                                .and_then(|id| session.avatars.get(id).cloned())
                                .or_else(|| {
                                    self.settings
                                        .friends
                                        .iter()
                                        .find(|friend| friend.room_peer == message.author)
                                        .and_then(|friend| {
                                            self.friend_avatars.get(friend.address.id)
                                        })
                                        .cloned()
                                })
                        },
                    );
                    self.output
                        .send(RoomEvent::Message(session.message_view(message)));
                    if let Some(attention) = attention {
                        self.output.send(RoomEvent::Attention(attention));
                    }
                    session.apply_pending_reactions(&self.history, &self.output, &target);
                } else if let Ok(Some(change)) = MessageChange::from_snapshot(&message) {
                    session.queue_change(message.author, change);
                }
                if accepted {
                    session.pending_send = None;
                    self.output.send(RoomEvent::SendAccepted);
                }
            }
            Event::Reaction { actor, change } => {
                session.receive_reaction(&self.history, &self.output, actor, change);
            }
            // Local changes are already saved before they are published.
            Event::MessageChanged { author, change } if author != session.own_id => {
                session.queue_change(author, change);
            }
            Event::Status(status) => {
                let settled = session.room.as_ref().is_some_and(|room| {
                    !room.private_call
                        && self.settings.pending_room_admission.as_ref() == Some(&room.id)
                }) && matches!(status, Notice::Reconnecting);
                if let Notice::Connection(Operation::Room, cause) = &status {
                    session.terminal_failure = Some(cause.clone());
                }
                if settled {
                    self.clear_pending_admission();
                }
                self.output.send(RoomEvent::Status(status));
            }
            _ => {}
        }
        if policy_changed
            && let Some(snapshot) = self
                .room
                .as_ref()
                .and_then(|session| session.policy_snapshot(&self.settings))
        {
            self.output.send(RoomEvent::Management(snapshot));
        }
    }
}

impl Session {
    pub(super) fn publish_presence(&mut self, settings: &Settings, activity: Option<&str>) {
        let state = self.voice.state();
        let speaking = self.voice.speaking();
        let advertised = (state, speaking);
        let capture = self.sharing.presence();
        let hevc_decode = self.sharing.supports_hevc_decode();
        let named_room = self.room.as_ref().filter(|_| self.room_name_pending);
        if self.sharing.hevc_advertised == Some(hevc_decode)
            && named_room.is_none()
            && !self.sharing.telemetry_pending()
            && capture == self.sharing.advertised
            && (self.published_voice == Some(advertised)
                || (self.published_voice.is_none() && state.channel.is_none()))
        {
            return;
        }
        if self
            .connection
            .commands()
            .try_send_with(&mut || {
                let mut profile = settings.profile_presence.clone();
                profile.activity = activity.map(str::to_owned);
                let mut presence = Presence::profile_update(
                    profile,
                    named_room.map(|room| settings.room_display_name(Some(&room.id))),
                    state.muted,
                    state.deafened,
                    speaking,
                );
                presence.hevc_decode = hevc_decode;
                presence.sharing = capture.0;
                presence.system_audio = capture.1;
                self.sharing.fill_media_report(&mut presence);
                Command::Presence(presence)
            })
            .is_ok()
        {
            self.published_voice = Some(advertised);
            self.sharing.advertised = capture;
            self.sharing.hevc_advertised = Some(hevc_decode);
            self.sharing.telemetry_sent();
            if named_room.is_some() {
                self.room_name_pending = false;
            }
        }
    }

    pub(super) fn flush_admissions(&mut self) {
        if self.publish_invitation
            && self
                .connection
                .commands()
                .try_send(Command::CreateInvitation(InvitationLifetime::default()))
                .is_ok()
        {
            self.publish_invitation = false;
        }
        self.connection.retry_automatic_admissions();
    }
}
