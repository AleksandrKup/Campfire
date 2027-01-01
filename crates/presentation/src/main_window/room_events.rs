use super::{
    MAX_VISIBLE_MESSAGES, MainWindow, Message, RoomTransition, SavedRoom, Status, chat,
    chat_actions, reactions, room_drafts::Drafts, room_management,
};
use campfire_application::{
    calls as call_workspace, chat::drafts::RoomDraftSnapshot,
    chat::room_files::Destination as FileDestination, history::retention::Event as RetentionEvent,
    notifications, room::RoomEvent, room::RoomWorkspace, room::notice::Notice,
};
use iced::Task;
use std::{collections::HashMap, time::Instant};

fn restore_composer(
    drafts: &mut Drafts,
    sending: &mut bool,
    room_id: String,
    snapshot: RoomDraftSnapshot,
) {
    // Answering a call can replace the session without a preceding Left.
    // Its last message is drained in the background without a SendAccepted.
    *sending = false;
    drafts.restore(room_id, snapshot);
}

impl<Workspace: RoomWorkspace, Exporter> MainWindow<Workspace, Exporter> {
    pub(super) fn apply_room_event(&mut self, event: RoomEvent) -> Option<notifications::Delivery> {
        if self.transition == Some(RoomTransition::Leaving)
            && !matches!(
                event,
                RoomEvent::Left
                    | RoomEvent::Library(_)
                    | RoomEvent::Unread(_)
                    | RoomEvent::GameActivity { .. }
                    | RoomEvent::NetworkSettings(_)
                    | RoomEvent::NotificationsChanged(_)
                    | RoomEvent::HistoryRetention(_)
                    | RoomEvent::Updates(_)
                    | RoomEvent::Attention(_)
                    | RoomEvent::Call(_)
            )
        {
            return None;
        }
        match event {
            RoomEvent::ResumingAdmission => {
                if self.room.is_none() && self.transition.is_none() {
                    self.transition = Some(RoomTransition::Opening);
                    self.status = Status::notice(Notice::Connecting, self.copy.room_status);
                }
            }
            RoomEvent::Management(snapshot) => {
                if self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == snapshot.session)
                {
                    self.room_management.snapshot = Some(snapshot);
                }
            }
            RoomEvent::ManagementFailed(error) => {
                self.room_management.error = Some(error);
                if !self.room_management.open {
                    self.status = Some(crate::localization::tr!(room_policy_unavailable).into());
                }
            }
            RoomEvent::InvitationCopied(invite) => {
                self.room_management.error = None;
                self.clipboard_invitation = Some(invite);
                self.status = Some(self.copy.invite_copied.into());
            }
            RoomEvent::GameActivity { title, error } => {
                self.settings.set_playing_game(title, error)
            }
            RoomEvent::ProfileFingerprints(fingerprints) => {
                if let Some(panel) = self
                    .profile_card
                    .as_mut()
                    .filter(|panel| panel.peer == fingerprints.peer)
                {
                    panel.fingerprints = Some(fingerprints);
                }
            }
            RoomEvent::VoiceQuality { session, snapshot } => {
                if self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == session)
                {
                    self.quality.replace(snapshot);
                }
            }
            RoomEvent::Unread(room) => {
                if self
                    .read_pending
                    .as_ref()
                    .is_some_and(|(id, _)| id == &room.id)
                {
                    self.read_pending = None;
                }
                self.unread.insert(room.id.clone(), room);
            }
            RoomEvent::Library(result) => {
                self.library_pending = false;
                let completed_layout = self.layout_preview.take().is_some();
                match result {
                    Ok(change) => {
                        self.library = change.preferences;
                        if let Some(removed) = change.removed_room {
                            self.saved.retain(|room| room.id != removed);
                            self.unread.remove(&removed);
                            self.status = Some(self.copy.library.room_removed.into());
                        }
                    }
                    Err(_) => {
                        if self.transition == Some(RoomTransition::Leaving) {
                            self.transition = None;
                        }
                        self.status = Some(self.copy.library.save_failed.into());
                    }
                }
                if completed_layout {
                    self.participants_visible = self.library.layout.show_members;
                }
            }
            RoomEvent::Opened {
                mut room,
                history,
                drafts,
            } => {
                self.timeline.clear();
                self.room_management = room_management::Panel::default();
                self.quality_open = false;
                self.quality = Default::default();
                self.profile_card = None;
                self.chat_media.reset();
                self.chat_mentions.close();
                self.history_search.room_changed(Some(&room.id));
                if room.private_call {
                    room.title = self.copy.call.private_call.into();
                } else if let Some(saved) = self.saved.iter_mut().find(|saved| saved.id == room.id)
                {
                    saved.title.clone_from(&room.title);
                } else {
                    self.saved.push(SavedRoom {
                        id: room.id.clone(),
                        title: room.title.clone(),
                    });
                }
                let count = history.len().saturating_sub(MAX_VISIBLE_MESSAGES);
                self.reactions = reactions::Controls::default();
                for message in &history {
                    self.reactions.remember_message(message);
                }
                self.messages = history
                    .into_iter()
                    .skip(count)
                    .map(|message| chat::TimelineEntry::new(message, &self.time_zone, &[]))
                    .collect();
                restore_composer(&mut self.drafts, &mut self.sending, room.id.clone(), drafts);
                self.chat_actions = chat_actions::State::new(room.can_manage_shared_pins);
                self.files.set_destination(Some(FileDestination {
                    room_id: room.id.clone(),
                    session_id: room.session_id,
                    channel: self.drafts.channel(),
                }));
                self.members = Default::default();
                self.member_avatars.clear();
                self.reset_room_call_state();
                self.room_entry.dismiss();
                self.room = Some(room);
                self.transition = None;
                self.status = None;
                if let Some(jump) = self.pending_jump.take() {
                    self.go_to_message(jump);
                }
            }
            RoomEvent::Invitation(invitation) => {
                if let Some(room) = &mut self.room {
                    room.invitation = Some(invitation);
                }
            }
            RoomEvent::Members(mut members) => {
                self.reactions.remember_members(&members);
                if let Some(local) = members.iter_mut().find(|member| member.local) {
                    local.sync_local_voice(self.voice);
                }
                if let Some(peer) = self
                    .profile_card
                    .as_ref()
                    .and_then(|panel| panel.peer.as_ref())
                    && !members.iter().any(|member| &member.id == peer)
                    && self.contacts.friend_by_peer(peer).is_none()
                {
                    self.profile_card = None;
                }
                let mut previous = std::mem::take(&mut self.member_avatars);
                let mut images = HashMap::with_capacity(previous.len());
                for member in &mut members {
                    if let Some(avatar) = member.avatar.take() {
                        let image = previous
                            .remove(&member.id)
                            .filter(|image| image.same_source(&avatar))
                            .or_else(|| {
                                self.account_avatar
                                    .as_ref()
                                    .filter(|image| image.same_source(&avatar))
                                    .cloned()
                            })
                            .unwrap_or_else(|| avatar.into());
                        images.insert(member.id.clone(), image);
                    }
                }
                self.member_avatars = images;
                if self.members.replace(members) {
                    for entry in &mut self.messages {
                        entry.refresh_mentions(&self.members);
                    }
                    for entry in self.timeline.rows_mut() {
                        entry.refresh_mentions(&self.members);
                    }
                }
            }
            RoomEvent::MemberActivity { peer, activity } => {
                if let Some(member) = self.members.activity_for(&peer) {
                    member.apply_activity(activity, self.voice);
                }
            }
            RoomEvent::Message(message) => {
                self.apply_chat_message(message, super::timeline::Arrival::Received)
            }
            RoomEvent::MessageChanged(message) => {
                if let Some(room) = &self.room {
                    self.history_search.archive_changed(&room.id);
                }
                self.apply_chat_message(message, super::timeline::Arrival::Revision)
            }
            RoomEvent::Timeline { request, result } => {
                self.timeline
                    .apply(request, result, &self.time_zone, &self.members);
                for entry in self.timeline.rows(&self.messages) {
                    self.reactions.remember_message(&entry.message);
                }
            }
            RoomEvent::NetworkSettings(event) => self.settings.apply_network(event),
            RoomEvent::NotificationsChanged(event) => {
                self.settings.apply_notifications(event);
                if matches!(event, notifications::Event::Saved(_)) {
                    return self.notification_policy.dismiss();
                }
            }
            RoomEvent::HistoryRetention(event) => {
                if let RetentionEvent::ArchiveChanged { room_id } = &event {
                    self.history_search.archive_changed(room_id);
                    if self.room.as_ref().is_some_and(|room| &room.id == room_id) {
                        self.timeline.clear();
                    }
                }
                self.settings.apply_retention(event);
            }
            RoomEvent::Call(call_workspace::Event::Changed(snapshot)) => {
                if snapshot.incoming.is_some() && self.call_panel.snapshot.incoming.is_none() {
                    self.chat_web.close();
                }
                self.call_panel.snapshot = snapshot;
            }
            RoomEvent::Call(call_workspace::Event::Failed(error)) => self.report_call_error(error),
            RoomEvent::Call(call_workspace::Event::Ended(reason)) => {
                if self.voice.channel.is_none() {
                    self.call_panel.reset_stage();
                }
                self.status = Some((self.copy.call.ended)(reason).into())
            }
            RoomEvent::Call(call_workspace::Event::Missed(calls)) => {
                self.call_panel.missed = Some(calls)
            }
            RoomEvent::Call(call_workspace::Event::Layout(event)) => {
                use campfire_application::room::layout::Event;
                self.call_panel.layout_pending = false;
                match event {
                    Event::Room { session, layout } => {
                        if let Some(room) =
                            self.room.as_mut().filter(|room| room.session_id == session)
                        {
                            room.call_layout = layout;
                        }
                    }
                    Event::StreamsOnly(enabled) => self.call_panel.streams_only = enabled,
                    Event::Failed(error) => self.report_call_layout_error(error),
                }
            }
            RoomEvent::Updates(snapshot) => {
                if self.window.is_some() {
                    super::window_lifecycle::ExitRequest::on_update(
                        &mut self.close_request,
                        snapshot.status,
                    );
                }
                self.settings.apply_update(snapshot);
            }
            RoomEvent::Attention(attention) => {
                let visible = match attention.origin {
                    notifications::Origin::Room(channel) => {
                        self.call_chat_visible()
                            && self.room_input_available()
                            && self.drafts.channel() == channel
                    }
                    notifications::Origin::Direct(contact) => {
                        self.contacts.shows_conversation(&contact)
                    }
                    notifications::Origin::Call => true,
                    notifications::Origin::FriendOnline => false,
                };
                let preferences = self.settings.notification_preferences().desktop;
                if self.tray_visibility.is_focused()
                    && attention.origin == notifications::Origin::Call
                    && preferences.enabled
                    && preferences.calls
                    && self.settings.allows_notifications()
                {
                    self.status = Some(
                        (self.copy.settings.notifications.generic)(notifications::Kind::Call)
                            .into(),
                    );
                }
                return self.notification_policy.show(
                    preferences,
                    attention,
                    (self.tray_visibility.is_focused() && visible)
                        || !self.settings.allows_notifications(),
                    self.copy.settings.notifications.generic,
                    Instant::now(),
                );
            }
            RoomEvent::Status(status) => {
                self.status = Status::notice(status, self.copy.room_status)
            }
            RoomEvent::OpenFailed(error) => {
                self.pending_jump = None;
                self.transition = None;
                self.show_open_error(error);
            }
            RoomEvent::Left => {
                self.clear_room();
                self.transition = None;
                self.status = None;
            }
            RoomEvent::Closed(error) => {
                self.clear_room();
                if self.transition == Some(RoomTransition::Opening) {
                    self.show_open_error(error);
                } else {
                    self.status = Some(Status::error(error, self.copy.room_status));
                }
                self.transition = None;
            }
            RoomEvent::VoiceChanged(voice) => {
                self.voice_pending = false;
                if self.voice.channel != voice.channel {
                    self.call_panel.voice_page = voice.channel.is_some();
                    if let Some(channel) = voice.channel {
                        if let Some(room) = &mut self.room {
                            room.selected_voice_channel = channel;
                        }
                        self.contacts.close_page();
                    } else {
                        self.call_panel.reset_stage();
                    }
                }
                self.set_confirmed_voice(voice);
                self.status = None;
            }
            RoomEvent::ScreenShare { session, event } => {
                if self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == session)
                {
                    use campfire_application::screen_share::Event;
                    if let Event::MonitorFailed { peer, .. } | Event::MonitorStopped(peer) = &event
                    {
                        self.stream_window.monitor_ended(session, peer);
                    }
                    self.screen_share.apply(event);
                }
            }
            RoomEvent::PeerVoiceGain { session, result } => {
                if self
                    .room
                    .as_ref()
                    .is_some_and(|room| room.session_id == session)
                {
                    if let Ok(gain) = &result {
                        self.contacts.update_voice_gain(gain);
                    }
                    self.participant_voice
                        .apply(self.members.for_voice_update(), result);
                }
            }
            RoomEvent::VoiceFailed { error, state } => {
                self.voice_pending = false;
                if self.voice.channel.is_some() && state.channel.is_none() {
                    self.call_panel.reset_stage();
                }
                self.set_confirmed_voice(state);
                self.status = Some(Status::error(error, self.copy.room_status));
            }
            RoomEvent::ChatAction(result) => self.chat_actions.complete(result),
            RoomEvent::SharedPins(pins) => self.chat_actions.shared_pins_changed(pins),
            RoomEvent::Reactions(update) => {
                if let Some(message) = self
                    .timeline
                    .rows_mut()
                    .map(|entry| &mut entry.message)
                    .find(|message| update.target.matches(message))
                {
                    message.reactions = update.summary.clone();
                }
                if let Some(message) = self
                    .messages
                    .iter_mut()
                    .map(|entry| &mut entry.message)
                    .find(|message| update.target.matches(message))
                {
                    message.reactions = update.summary;
                }
                self.reactions.finished(update.local);
            }
            RoomEvent::ReactionFailed { error, local } => self.reactions.failed(error, local),
            RoomEvent::Files(event) => self.files.apply(event),
            RoomEvent::SendAccepted if self.sending => {
                self.drafts.edit(String::new());
                self.chat_mentions.close();
                self.chat_actions.clear_reply();
                self.chat_media.clear_selection();
                self.sending = false;
            }
            RoomEvent::SendFailed(error) if self.sending => {
                self.sending = false;
                self.status = Some(Status::error(error, self.copy.room_status));
            }
            RoomEvent::SendAccepted | RoomEvent::SendFailed(_) => {}
        }
        None
    }

    fn apply_chat_message(
        &mut self,
        message: campfire_application::room::RoomMessage,
        arrival: super::timeline::Arrival,
    ) {
        self.reactions.remember_message(&message);
        if message.deleted {
            self.files.deleted(&message);
        }
        self.chat_actions.message_changed(&message);
        self.timeline.apply_message(
            &mut self.messages,
            message,
            arrival,
            &self.time_zone,
            &self.members,
        );
    }

    pub(super) fn deliver_notification(
        &self,
        delivery: Option<notifications::Delivery>,
    ) -> Task<Message> {
        delivery.map_or_else(Task::none, |delivery| {
            Task::future(self.notification_publisher.clone().deliver(delivery)).discard()
        })
    }
}

#[test]
fn answering_a_call_releases_the_previous_send_and_restores_the_new_draft() {
    let mut drafts = Drafts::default();
    drafts.restore("chat".into(), RoomDraftSnapshot::default());
    drafts.edit("Waiting for storage".into());
    let mut sending = true;
    let mut incoming = RoomDraftSnapshot::default();
    incoming.texts[0] = "Unsent in the call".into();

    restore_composer(&mut drafts, &mut sending, "call".into(), incoming);

    assert!(!sending);
    assert_eq!(drafts.text(), "Unsent in the call");
}
