use super::Campfire;
use crate::call_states::{CallOutcome, CallTarget};
use crate::networking::room::{self, ChatMessage, Command, Event, Presence};
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn poll_events(&mut self) {
        self.poll_contacts();
        self.apply_audio_device_preferences();
        self.poll_pending_share();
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
            audio.muted.store(
                !self.call.talk_gate.permits_transmission(
                    self.settings.talk_shortcut,
                    self.settings.push_to_talk,
                    self.call.muted || self.call.deafened,
                    Instant::now(),
                    crate::talk_shortcut::is_key_down,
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
            if audio.transmitting.load(Ordering::Relaxed)
                && f32::from_bits(audio.level.load(Ordering::Relaxed)) > 0.025
            {
                self.call.last_spoke = Instant::now();
            }
            while let Ok(error) = audio.errors.try_recv() {
                self.status = error;
            }
        }
        if let Some(handle) = &self.room.handle {
            while let Ok((id, packet)) = handle.audio_events.try_recv() {
                if self.call.in_voice
                    && let Some(audio) = &self.call.audio
                {
                    let volume = self.settings.voice_volumes.get(&id).copied().unwrap_or(100);
                    if volume == 100 {
                        audio.receive(id, &packet);
                    } else {
                        audio.receive_with_volume(id, &packet, volume);
                    }
                }
            }
            while let Ok((id, packet)) = handle.system_audio_events.try_recv() {
                if self.players.contains_key(&id)
                    && id != self.room.own_id
                    && let Some(audio) = &self.call.audio
                {
                    audio.receive_system(&id, &packet);
                }
            }
            while let Ok((id, packet)) = handle.screen_events.try_recv() {
                if let Some(player) = self.players.get(&id) {
                    player.submit(packet);
                }
            }
        }
        for (id, player) in &self.players {
            if let Some(frame) = player.take_latest() {
                self.frames.insert(id.clone(), frame);
            }
            while let Ok(error) = player.errors.try_recv() {
                self.status = error;
            }
        }
        if let Some(sharing) = &self.sharing
            && let Ok(error) = sharing.errors.try_recv()
        {
            self.status = format!("Трансляция прервана. {error}");
            self.stop_share();
        }
        if let Some(capture) = &self.desktop_audio
            && let Ok(error) = capture.errors.try_recv()
        {
            self.status = error;
            self.desktop_audio.take();
        }
        while let Some(event) = self
            .room
            .handle
            .as_ref()
            .and_then(|network_handle| network_handle.events.try_recv().ok())
        {
            match event {
                Event::InvitationUpdated(mut invite) => {
                    if self.room.id.as_deref() == Some(invite.room_id().as_str()) {
                        invite.name = self.room.name.clone();
                        if let Err(error) = self.remember_invitation(&invite) {
                            self.status = error.to_string();
                        } else {
                            self.save_settings();
                            self.status = "Приглашение комнаты обновлено".into();
                        }
                    }
                }
                Event::AdmissionRequested { id, member } => {
                    self.room.admission_requests.push((id, member));
                }
                Event::AdmissionFinished(id) => {
                    self.room
                        .admission_requests
                        .retain(|(request_id, _)| request_id != &id);
                }
                Event::Ready { mut invite, own_id } => {
                    self.room.own_id = own_id;
                    if let Some(address) = &self.contact_address
                        && let Some(handle) = &self.room.handle
                    {
                        let _ = handle.commands.try_send(Command::Contact(address.clone()));
                    }
                    if let Some(name) = self.room.pending_name.take() {
                        invite.name = name;
                    }
                    self.room.name = invite.name.clone();
                    self.room.id = Some(invite.room_id());
                    self.chat.draft = self.settings.drafts.text(&invite.room_id());
                    if let Err(error) = self.remember_invitation(&invite) {
                        self.status = error.to_string();
                        continue;
                    }
                    self.save_settings();
                    self.status.clear();
                    if self.call.join_voice_when_ready {
                        self.call.join_voice_when_ready = false;
                        if let Err(error) = self.join_voice_channel() {
                            self.status = error.to_string();
                        }
                    }
                    if let Some(friend) = self.call.pending_friend_call.take()
                        && let Err(error) = self.send_friend_invitation(&friend)
                    {
                        self.status = error.to_string();
                    }
                    if let Some(id) = &self.room.id {
                        match std::fs::read_to_string(self.paths.chats.join(format!("{id}.jsonl")))
                        {
                            Ok(text) => {
                                for line in text.lines() {
                                    if let Ok(message) = serde_json::from_str::<ChatMessage>(line)
                                        && self.chat.seen.insert(message.id.clone())
                                    {
                                        if message.author != self.room.own_id
                                            && let Some(attachment) = &message.attachment
                                            && let Some(path) =
                                                crate::networking::files::existing_download(
                                                    &self.paths.files,
                                                    attachment,
                                                )
                                        {
                                            self.chat
                                                .downloaded
                                                .insert(attachment.id.clone(), path);
                                        }
                                        self.chat.messages.push(message);
                                    }
                                }
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(_) => self.status = "Не удалось прочитать историю сообщений".into(),
                        }
                    }
                }
                Event::ConnectionStatus(status) => {
                    self.room.connection_status = status;
                }
                Event::Members(members) => {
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
                }
                Event::Message(message) => {
                    if !self.chat.seen.insert(message.id.clone()) {
                        continue;
                    }
                    if message.author == self.room.own_id
                        && message.attachment.is_some()
                        && self.status == "Подготовка файла…"
                    {
                        self.status.clear();
                    }
                    if let Some(room) = &self.room.id {
                        let result = (|| -> anyhow::Result<()> {
                            let mut file = OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(self.paths.chats.join(format!("{room}.jsonl")))?;
                            serde_json::to_writer(&mut file, &message)?;
                            file.write_all(b"\n")?;
                            Ok(())
                        })();
                        if let Err(error) = result {
                            eprintln!("history: {error:#}");
                            self.status = "Не удалось сохранить сообщение".into();
                        }
                    }
                    self.chat.messages.push(message);
                }
                Event::Status(status) => self.status = status,
                Event::FileSaved { id, path } => {
                    self.chat.attachments.downloaded(&id);
                    self.chat.file_verifications.remove(&id);
                    self.chat.downloaded.insert(id, path);
                    self.status = "Файл скачан".into();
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
                    if self
                        .settings
                        .blocked_contacts
                        .contains_key(&profile.address.id.to_string())
                        || self.settings.blocks_room_peer(&peer)
                    {
                        if let Some(handle) = &self.room.handle {
                            let _ = handle.commands.try_send(Command::FriendDeclined { peer });
                        }
                        continue;
                    }
                    if !self
                        .settings
                        .friends
                        .iter()
                        .any(|friend| friend.address.id == profile.address.id)
                    {
                        self.friend_request = Some((peer, profile));
                    }
                }
                Event::FriendAccepted { peer, profile } => {
                    if self.pending_friends.get(&peer) == Some(&profile.token) {
                        self.pending_friends.remove(&peer);
                        self.store_friend(profile);
                        self.status = "Друг добавлен".into();
                    }
                }
                Event::Ring {
                    peer,
                    name,
                    call_id,
                } => self.receive_call(CallTarget::RoomPeer(peer), name, None, call_id),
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
                Event::FriendDeclined { peer } => {
                    self.pending_friends.remove(&peer);
                    self.status = "Запрос в друзья отклонён".into();
                }
            }
        }
        if self.room.presence_tick.elapsed() >= Duration::from_millis(100) {
            let presence = Presence {
                display_name: Some(self.settings.room_display_name(self.room.id.as_deref())),
                voice: self.call.in_voice,
                muted: self.call.muted,
                deafened: self.call.deafened,
                sharing: self.sharing.is_some(),
                speaking: self.call.in_voice
                    && !self.call.muted
                    && !self.call.deafened
                    && self.call.last_spoke.elapsed() < Duration::from_millis(180),
                system_audio: self.desktop_audio.is_some(),
            };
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
    }
}
