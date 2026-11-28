use super::Campfire;
use crate::call_states::{CallOutcome, CallTarget};
use crate::localization::tr;
use crate::networking::room::{self, Command, Event, Presence};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn poll_events(&mut self, context: &eframe::egui::Context) {
        if self.status == room::HISTORY_WRITE_PENDING
            && self
                .room
                .id
                .as_deref()
                .is_some_and(|room| !self.history_storage.has_pending_messages(room))
        {
            self.status.clear();
        }
        self.poll_contacts(context);
        self.poll_attachment_picker();
        self.poll_history_retention();
        self.reconcile_unread_after_cleanup();
        self.apply_audio_device_preferences();
        self.poll_pending_share();
        self.retry_pending_unwatches();
        if let Some(receiver) = &self.source_loading
            && let Ok(result) = receiver.try_recv()
        {
            self.source_loading = None;
            match result {
                Ok(sources) => self.sources = sources,
                Err(error) => self.status = error,
            }
        }
        if let Some(audio) = &self.call.audio {
            #[cfg(target_os = "linux")]
            let global_talk = !(self.call.muted || self.call.deafened)
                && self.global_shortcuts.as_ref().is_ok_and(|registration| {
                    registration.global_talk_pressed(self.settings.talk_shortcut)
                });
            #[cfg(windows)]
            let global_talk = false;
            audio.muted.store(
                !self.call.talk_gate.permits_transmission(
                    self.settings.talk_shortcut,
                    self.settings.push_to_talk,
                    self.call.muted || self.call.deafened,
                    Instant::now(),
                    |key| global_talk || crate::talk_shortcut::is_key_down(key, context),
                ),
                Ordering::Relaxed,
            );
            audio.deafened.store(self.call.deafened, Ordering::Relaxed);
            audio.microphone_gain(self.settings.microphone_gain_percent);
            audio.set_echo_cancellation(self.settings.echo_cancellation);
            audio.set_capture_effects(self.capture_effects());
            audio.set_voice_activation(self.effective_voice_activation());
            if audio.input_clipped.swap(false, Ordering::Relaxed) {
                self.last_microphone_clip = Some(Instant::now());
            }
            if audio.speech_activity.swap(false, Ordering::Relaxed)
                && !audio.muted.load(Ordering::Relaxed)
                && !self.call.deafened
            {
                self.call.last_spoke = Instant::now();
            }
            while let Ok(error) = audio.errors.try_recv() {
                self.status = error;
            }
        }
        for (id, player) in &self.players {
            let (frame, next) = player.take_due(Instant::now());
            if let Some(frame) = frame {
                self.frames.insert(id.clone(), frame);
            }
            if let Some(delay) = next {
                context.request_repaint_after_for(delay, eframe::egui::ViewportId::ROOT);
            }
            while let Ok(error) = player.errors.try_recv() {
                self.status = error;
            }
        }
        if let Some(sharing) = &self.sharing
            && let Ok(error) = sharing.errors.try_recv()
        {
            self.status = tr!(stream_interrupted, error = error);
            self.stop_share();
        }
        if let Some(capture) = &self.desktop_audio
            && let Ok(error) = capture.errors.try_recv()
        {
            self.status = error;
            self.desktop_audio.take();
        }
        const ROOM_EVENTS_PER_FRAME: usize = 24;
        let mut remaining_room_events = ROOM_EVENTS_PER_FRAME;
        let room_event_deadline = Instant::now() + Duration::from_millis(4);
        while remaining_room_events > 0
            && Instant::now() < room_event_deadline
            && let Some(event) = self
                .room
                .handle
                .as_ref()
                .and_then(|network_handle| network_handle.events.try_recv().ok())
        {
            remaining_room_events -= 1;
            match event {
                Event::InvitationUpdated(mut invite) => {
                    if self.room.id.as_deref() == Some(invite.room_id().as_str()) {
                        invite.name = self.room.name.clone();
                        if let Err(error) = self.remember_invitation(&invite) {
                            self.status = error.to_string();
                        } else {
                            self.save_settings();
                            // Route/address refreshes are background maintenance, not notices.
                            if self.status == super::invitations::INVITATION_PROGRESS {
                                self.status.clear();
                            }
                        }
                    }
                }
                Event::AdmissionRequested { id, member } => {
                    // The room runtime emits this only after validating the invite,
                    // authenticated member and organizer authority.
                    #[cfg(test)]
                    let auto_admit = self.settings.approve_room_invites_automatically;
                    #[cfg(not(test))]
                    let auto_admit = true;
                    let admitted = auto_admit
                        && self.room.handle.as_ref().is_some_and(|handle| {
                            handle
                                .commands
                                .try_send(Command::AdmissionDecision {
                                    id: id.clone(),
                                    allow: true,
                                })
                                .is_ok()
                        });
                    if !admitted {
                        self.room.admission_requests.push((id, member));
                    }
                }
                Event::AdmissionFinished(id) => {
                    self.room
                        .admission_requests
                        .retain(|(request_id, _)| request_id != &id);
                }
                Event::LocalUdpAddress(address) => self.room.local_udp_address = Some(address),
                Event::RouterMapping(status) => {
                    if let room::PortMappingStatus::Active { local, .. } = &status {
                        self.room.local_udp_address = Some(*local);
                    }
                    self.room.router_mapping_status = Some(status);
                    self.send_pending_room_calls();
                }
                Event::Ready { mut invite, own_id } => {
                    self.room.connecting_id = None;
                    self.room.own_id = own_id;
                    self.room.private_call = invite.private_call_members.is_some();
                    self.room.private_idle_since = self.room.private_call.then(Instant::now);
                    if let Some(address) = &self.contact_address
                        && let Some(handle) = &self.room.handle
                    {
                        handle.publish_contact(address.clone());
                    }
                    if let Some(name) = self.room.pending_name.take() {
                        invite.name = name;
                    }
                    self.room.name = invite.name.clone();
                    self.room.id = Some(invite.room_id());
                    self.chat.channel = self
                        .settings
                        .selected_text_channels
                        .get(&invite.room_id())
                        .copied()
                        .unwrap_or_default();
                    self.chat.draft = self
                        .settings
                        .drafts
                        .text(&self.chat.channel.scope(&invite.room_id()));
                    if let Err(error) = self.remember_invitation(&invite) {
                        self.status = error.to_string();
                        continue;
                    }
                    self.save_settings();
                    self.status.clear();
                    if invite.host.id.to_string() == self.room.own_id {
                        self.cancel_pending_room();
                    } else if self.settings.pending_room_admission.is_some() {
                        self.status = tr!(room_saved_waiting_for_members).into();
                    }
                    if !self.room.private_call
                        && !invite.validity.automatic_admission
                        && invite.host.id.to_string() == self.room.own_id
                        && let Some(handle) = &self.room.handle
                    {
                        let _ = handle
                            .commands
                            .try_send(Command::CreateInvitation(self.room.invitation_lifetime));
                    }
                    self.call.voice_channel = self
                        .settings
                        .selected_voice_channel(self.room.id.as_deref());
                    if let Some(channel) = self.call.pending_voice_channel.take() {
                        self.call.voice_channel = channel;
                        if let Some(room_id) = &self.room.id
                            && !self.room.private_call
                        {
                            self.settings
                                .selected_voice_channels
                                .insert(room_id.clone(), channel);
                            self.settings_changed_at = Some(Instant::now());
                        }
                        if let Err(error) = self.join_voice_channel() {
                            self.status = error.to_string();
                        }
                    }
                    self.send_pending_room_calls();
                    if let Some(id) = self.room.id.clone() {
                        self.load_room_history(&id);
                    }
                }
                Event::AdmissionDelegations(delegations) => {
                    self.room.admission_delegations = delegations;
                }
                Event::SharedPins(pins) => {
                    self.room.shared_pins = pins;
                }
                Event::MemberAccess(decisions) => {
                    self.room.access_decisions = decisions;
                }
                Event::AccessRevoked => {
                    self.leave_room();
                    self.status = tr!(the_room_owner_revoked_access_for_this_key).into();
                }
                Event::ConnectionStatus(status) => {
                    self.room.connection_status = status;
                    self.fetch_room_avatars();
                }
                Event::Members(members) => {
                    self.refresh_contact_routes_from_room(&members);
                    if members.len() > 1 && self.settings.pending_room_admission.is_some() {
                        self.cancel_pending_room();
                        self.status.clear();
                    }
                    self.observe_media_samples(&members);
                    let removed = self
                        .room
                        .members
                        .iter()
                        .filter(|old| {
                            !members
                                .iter()
                                .any(|member| member.address.id == old.address.id)
                        })
                        .map(|member| member.address.id.to_string())
                        .collect::<Vec<_>>();
                    for id in removed {
                        self.room.connection_status.remove(&id);
                        self.room.avatars.remove(&id);
                        let target = CallTarget::RoomPeer(id.clone());
                        self.clear_disconnected_incoming(&target);
                        if let Some(call) = self.call.outgoing_calls.entries.get(&target) {
                            let call_id = call.call_id.clone();
                            self.call.outgoing_calls.failed(&target, &call_id);
                        }
                        self.remove_view(&id);
                        if let Some(audio) = &self.call.audio {
                            audio.remove_peer(&id);
                        }
                    }
                    let ended = members
                        .iter()
                        .filter(|member| {
                            member.address.id.to_string() != self.room.own_id
                                && !member.presence.sharing
                        })
                        .map(|member| member.address.id.to_string())
                        .filter(|id| self.players.contains_key(id))
                        .collect::<Vec<_>>();
                    for id in ended {
                        self.remove_view(&id);
                    }
                    if self.call.in_voice
                        && self.settings.notification_sounds.participant_activity
                        && self.settings.notification_sounds.volume_percent > 0
                        && let Some(sound) = crate::notification_sounds::voice_activity_sound(
                            &self.room.members,
                            &members,
                            &self.room.own_id,
                        )
                        && let Some(audio) = &self.call.audio
                    {
                        audio.participant_sound(
                            sound,
                            self.settings.notification_sounds.volume_percent,
                        );
                    }
                    for member in &members {
                        if member.presence.voice {
                            let peer = member.address.id.to_string();
                            self.call.outgoing_calls.answer(
                                &CallTarget::RoomPeer(peer.clone()),
                                None,
                                true,
                            );
                            for friend in &self.settings.friends {
                                if friend.room_peer == peer {
                                    self.call.outgoing_calls.answer(
                                        &CallTarget::Contact(friend.address.id.to_string()),
                                        None,
                                        true,
                                    );
                                }
                            }
                        }
                    }
                    self.room.members = members;
                    self.fetch_room_avatars();
                }
                Event::Avatar { peer, avatar } => {
                    self.room.avatars.receive(&peer, avatar);
                }
                Event::MessageChanged { author, change } => {
                    self.receive_message_change(author, change)
                }
                Event::Reaction { actor, change } => self.receive_reaction(actor, change),
                Event::Message(message) => {
                    let key = crate::chat::MessageKey::from(&message);
                    let location = self
                        .room
                        .handle
                        .as_ref()
                        .and_then(|handle| handle.take_history_location(&key));
                    let received_at =
                        location.map_or_else(room::timestamp, |(_, received_at)| received_at);
                    if let Some(index) = &mut self.chat.timeline.index
                        && !index.add(
                            &message,
                            location.and_then(|(offset, _)| offset),
                            received_at,
                        )
                    {
                        self.receive_message_snapshot(message);
                        continue;
                    }
                    if !self
                        .chat
                        .seen
                        .insert(crate::chat::MessageKey::from(&message))
                    {
                        self.receive_message_snapshot(message);
                        continue;
                    }
                    if message.author == self.room.own_id
                        && message.has_files()
                        && (self.status == "Подготовка файла…"
                            || self.status.starts_with("Подготовка сообщения: файлов "))
                    {
                        self.status.clear();
                    }
                    self.notify_message(&message);
                    if let Some(room_id) = &self.room.id
                        && self.settings.read_markers.receive(
                            &message.channel.scope(room_id),
                            &message,
                            &self.room.own_id,
                        )
                    {
                        self.settings_changed_at.get_or_insert_with(Instant::now);
                    }
                    self.chat
                        .received_at
                        .insert(crate::chat::MessageKey::from(&message), received_at);
                    let key = crate::chat::MessageKey::from(&message);
                    self.chat
                        .automatic_images
                        .enqueue(&message, &self.room.own_id);
                    self.chat.messages.push(message);
                    self.apply_pending_reactions(&key);
                }
                Event::Status(status) => self.status = status,
                Event::FileSaved { id, path } => {
                    self.chat.attachments.invalidate_inline_image(&id);
                    self.chat.file_verifications.remove(&id);
                    let automatic = self.chat.automatic_images.saved(&id);
                    self.chat.downloaded.insert(id, path);
                    if !automatic {
                        self.status = tr!(file_downloaded).into();
                    }
                }
                Event::DownloadStarted { id, progress } => {
                    self.chat.downloads.insert(id, progress);
                }
                Event::FileVerified { id, result } => {
                    let status = match result {
                        Ok(()) => crate::ui::file_transfer::VerificationStatus::Valid {
                            checked_at: room::timestamp(),
                        },
                        Err(error) => crate::ui::file_transfer::VerificationStatus::Failed(error),
                    };
                    self.chat.file_verifications.insert(id, status);
                }
                Event::FriendRequest { peer, profile } => {
                    self.receive_friend_request(peer, profile)
                }
                Event::FriendAccepted {
                    peer,
                    request_token,
                    profile,
                } => self.receive_friend_acceptance(&peer, &request_token, profile),
                Event::Ring {
                    peer,
                    name,
                    call_id,
                    channel,
                } => self.receive_call(CallTarget::RoomPeer(peer), name, None, call_id, channel),
                Event::CallAnswered { peer, signal } => {
                    self.receive_call_answer(CallTarget::RoomPeer(peer), Some(signal), false)
                }
                Event::OutgoingRoomCall { call_id, targets } => {
                    if self.call.queued_room_call.as_ref() != Some(&call_id) {
                        for member in targets {
                            let _ = self.send_call_outcome(
                                &CallTarget::RoomPeer(member.address.id.to_string()),
                                Some(call_id.clone()),
                                CallOutcome::Cancelled,
                            );
                        }
                        continue;
                    }
                    self.call.queued_room_call = None;
                    for member in targets {
                        let target = CallTarget::RoomPeer(member.address.id.to_string());
                        self.call.outgoing_calls.start(
                            target.clone(),
                            member.name,
                            call_id.clone(),
                            Instant::now(),
                            Some(member.structured_calls),
                        );
                        self.call.outgoing_calls.delivered(
                            &target,
                            &call_id,
                            member.structured_calls,
                        );
                    }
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
                } => self.receive_friend_decision_ack(&peer, &request_token),
            }
        }
        if remaining_room_events == 0 || Instant::now() >= room_event_deadline {
            context.request_repaint_of(eframe::egui::ViewportId::ROOT);
        }
        if self.room.presence_tick.elapsed() >= Duration::from_millis(100) {
            let mut presence = Presence {
                profile: self.live_profile_presence().in_shared_room(),
                avatar_digest: None,
                display_name: Some(self.settings.room_display_name(self.room.id.as_deref())),
                voice: self.call.in_voice,
                voice_channel: None,
                voice_epoch: 0,
                muted: self.call.muted,
                deafened: self.call.deafened,
                sharing: self.sharing.is_some(),
                stream_target_bps: self.sharing.as_ref().and_then(|share| {
                    let target = share.stats.target_bits_per_second.load(Ordering::Relaxed);
                    (target > 0).then_some(target)
                }),
                stream_encoded_bps: self.sharing.as_ref().map(|share| {
                    // Avoid broadcasting minor rate-meter fluctuations.
                    share.stats.measured_bits_per_second() / 50_000 * 50_000
                }),
                stream_encoded_fps: self
                    .sharing
                    .as_ref()
                    .map(|share| share.stats.measured_frames_per_second()),
                stream_captured_fps: self.sharing.as_ref().map(|share| {
                    share
                        .stats
                        .captured_frames_per_second
                        .load(Ordering::Relaxed)
                }),
                stream_source_stages: None,
                stream_pressure: self.sharing.as_ref().and(self.room.handle.as_ref()).map(
                    |handle| {
                        let feedback = handle.video_send_pressure.feedback();
                        crate::networking::room::StreamPressure {
                            blocked_writes: feedback.blocked_writes,
                            delay_samples: feedback.delay_samples,
                            loss_samples: feedback.loss_samples,
                        }
                    },
                ),
                speaking: self.call.in_voice
                    && !self.call.muted
                    && !self.call.deafened
                    && self.call.last_spoke.elapsed() < Duration::from_millis(180),
                system_audio: self.desktop_audio.is_some(),
                stream_viewers: Vec::new(),
                stream_capture_target_fps: self
                    .sharing
                    .as_ref()
                    .map(|_| self.settings.screen_frames_per_second),
                media_sample_id: None,
                viewer_stream_samples: Vec::new(),
                voice_link_samples: Vec::new(),
            };
            self.refresh_media_samples(&mut presence);
            if let Some(handle) = &self.room.handle {
                handle.audio.apply_presence(&mut presence);
            }
            if presence != self.room.last_presence
                && let Some(handle) = &self.room.handle
                && handle
                    .commands
                    .try_send(Command::Presence(presence.clone()))
                    .is_ok()
            {
                self.room.last_presence = presence;
            }
            self.room.presence_tick = Instant::now();
        }
        self.publish_room_avatar();
        self.poll_private_call();
    }
}
