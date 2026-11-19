use super::{Campfire, SavedRoom};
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
        if let Some(receiver) = &self.source_loading
            && let Ok(result) = receiver.try_recv()
        {
            self.source_loading = None;
            match result {
                Ok(sources) => self.sources = sources,
                Err(error) => self.status = error,
            }
        }
        if let Some(audio) = &self.audio {
            audio.muted.store(
                !self.talk_gate.permits_transmission(
                    self.settings.talk_shortcut,
                    self.settings.push_to_talk,
                    self.muted || self.deafened,
                    Instant::now(),
                    crate::talk_shortcut::is_key_down,
                ),
                Ordering::Relaxed,
            );
            audio.deafened.store(self.deafened, Ordering::Relaxed);
            audio.microphone_gain(self.settings.microphone_gain_percent);
            audio.set_voice_activation(self.effective_voice_activation());
            if audio.input_clipped.swap(false, Ordering::Relaxed) {
                self.last_microphone_clip = Some(Instant::now());
            }
            if audio.transmitting.load(Ordering::Relaxed)
                && f32::from_bits(audio.level.load(Ordering::Relaxed)) > 0.025
            {
                self.last_spoke = Instant::now();
            }
            while let Ok(error) = audio.errors.try_recv() {
                self.status = error;
            }
        }
        if let Some(handle) = &self.handle {
            while let Ok((id, packet)) = handle.audio_events.try_recv() {
                if self.in_voice
                    && let Some(audio) = &self.audio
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
                    && id != self.own_id
                    && let Some(audio) = &self.audio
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
            self.status = error;
            self.stop_share();
        }
        if let Some(capture) = &self.desktop_audio
            && let Ok(error) = capture.errors.try_recv()
        {
            self.status = error;
            self.desktop_audio.take();
        }
        while let Some(event) = self
            .handle
            .as_ref()
            .and_then(|network_handle| network_handle.events.try_recv().ok())
        {
            match event {
                Event::Ready { mut invite, own_id } => {
                    self.own_id = own_id;
                    if let Some(address) = &self.contact_address
                        && let Some(handle) = &self.handle
                    {
                        let _ = handle.commands.try_send(Command::Contact(address.clone()));
                    }
                    if let Some(name) = self.pending_room_name.take() {
                        invite.name = name;
                    }
                    self.room_name = invite.name.clone();
                    self.room_id = Some(invite.room_id());
                    self.draft = self.settings.drafts.text(&invite.room_id());
                    self.invite_output = invite.encode().unwrap_or_default();
                    self.settings.last_invite = self.invite_output.clone();
                    let room = SavedRoom {
                        name: self.room_name.clone(),
                        invite: self.invite_output.clone(),
                        id: invite.room_id(),
                    };
                    if let Some(saved) = self
                        .settings
                        .rooms
                        .iter_mut()
                        .find(|saved_room| saved_room.id == room.id)
                    {
                        *saved = room;
                    } else {
                        self.settings.rooms.push(room);
                    }
                    self.save_settings();
                    self.status.clear();
                    if self.join_voice_when_ready {
                        self.join_voice_when_ready = false;
                        if let Err(error) = self.join_voice_channel() {
                            self.status = error.to_string();
                        }
                    }
                    if let Some(friend) = self.pending_friend_call.take()
                        && let Err(error) = self.send_friend_invitation(&friend)
                    {
                        self.status = error.to_string();
                    }
                    if let Some(id) = &self.room_id {
                        match std::fs::read_to_string(self.paths.chats.join(format!("{id}.jsonl")))
                        {
                            Ok(text) => {
                                for line in text.lines() {
                                    if let Ok(message) = serde_json::from_str::<ChatMessage>(line)
                                        && self.seen.insert(message.id.clone())
                                    {
                                        if message.author != self.own_id
                                            && let Some(attachment) = &message.attachment
                                            && let Some(path) =
                                                crate::networking::files::existing_download(
                                                    &self.paths.files,
                                                    attachment,
                                                )
                                        {
                                            self.downloaded.insert(attachment.id.clone(), path);
                                        }
                                        self.messages.push(message);
                                    }
                                }
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(_) => self.status = "Не удалось прочитать историю сообщений".into(),
                        }
                    }
                }
                Event::ConnectionStatus(status) => {
                    self.connection_status = status;
                }
                Event::Members(members) => {
                    let removed = self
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
                        self.connection_status.remove(&id);
                        let target = CallTarget::RoomPeer(id.clone());
                        self.clear_disconnected_incoming(&target);
                        if let Some(call) = self.outgoing_calls.entries.get(&target) {
                            let call_id = call.call_id.clone();
                            self.outgoing_calls.failed(&target, &call_id);
                        }
                        self.remove_view(&id);
                        if let Some(audio) = &self.audio {
                            audio.remove_peer(&id);
                        }
                    }
                    let ended = members
                        .iter()
                        .filter(|member| {
                            member.address.id.to_string() != self.own_id && !member.presence.sharing
                        })
                        .map(|member| member.address.id.to_string())
                        .filter(|id| self.players.contains_key(id))
                        .collect::<Vec<_>>();
                    for id in ended {
                        self.remove_view(&id);
                    }
                    if self.in_voice
                        && self.settings.notification_sounds.participant_activity
                        && self.settings.notification_sounds.volume_percent > 0
                        && let Some(sound) = crate::notification_sounds::voice_activity_sound(
                            &self.members,
                            &members,
                            &self.own_id,
                        )
                        && let Some(audio) = &self.audio
                    {
                        audio.participant_sound(
                            sound,
                            self.settings.notification_sounds.volume_percent,
                        );
                    }
                    for member in &members {
                        if member.presence.voice {
                            let peer = member.address.id.to_string();
                            self.outgoing_calls.answer(
                                &CallTarget::RoomPeer(peer.clone()),
                                None,
                                true,
                            );
                            for friend in &self.settings.friends {
                                if friend.room_peer == peer {
                                    self.outgoing_calls.answer(
                                        &CallTarget::Contact(friend.address.id.to_string()),
                                        None,
                                        true,
                                    );
                                }
                            }
                        }
                    }
                    self.members = members;
                }
                Event::Message(message) => {
                    if !self.seen.insert(message.id.clone()) {
                        continue;
                    }
                    if message.author == self.own_id
                        && message.attachment.is_some()
                        && self.status == "Подготовка файла…"
                    {
                        self.status.clear();
                    }
                    if let Some(room) = &self.room_id {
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
                    self.messages.push(message);
                }
                Event::Status(status) => self.status = status,
                Event::FileSaved { id, path } => {
                    self.file_verifications.remove(&id);
                    self.downloaded.insert(id, path);
                    self.status = "Файл скачан".into();
                }
                Event::DownloadStarted { id, progress } => {
                    self.downloads.insert(id, progress);
                }
                Event::FileVerified { id, result } => {
                    let status = match result {
                        Ok(()) => crate::ui::file_transfer::VerificationStatus::Valid {
                            checked_at: room::timestamp(),
                        },
                        Err(error) => crate::ui::file_transfer::VerificationStatus::Failed(error),
                    };
                    self.file_verifications.insert(id, status);
                }
                Event::FriendRequest { peer, profile } => {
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
                    if self.queued_room_call.as_ref() != Some(&call_id) {
                        for member in targets {
                            let _ = self.send_call_outcome(
                                &CallTarget::RoomPeer(member.address.id.to_string()),
                                Some(call_id.clone()),
                                CallOutcome::Cancelled,
                            );
                        }
                        continue;
                    }
                    self.queued_room_call = None;
                    for member in targets {
                        let target = CallTarget::RoomPeer(member.address.id.to_string());
                        self.outgoing_calls.start(
                            target.clone(),
                            member.name,
                            call_id.clone(),
                            Instant::now(),
                            Some(member.structured_calls),
                        );
                        self.outgoing_calls
                            .delivered(&target, &call_id, member.structured_calls);
                    }
                }
                Event::FriendDeclined { peer } => {
                    self.pending_friends.remove(&peer);
                    self.status = "Запрос в друзья отклонён".into();
                }
            }
        }
        if self.presence_tick.elapsed() >= Duration::from_millis(100) {
            let presence = Presence {
                voice: self.in_voice,
                muted: self.muted,
                deafened: self.deafened,
                sharing: self.sharing.is_some(),
                speaking: self.in_voice
                    && !self.muted
                    && !self.deafened
                    && self.last_spoke.elapsed() < Duration::from_millis(180),
                system_audio: self.desktop_audio.is_some(),
            };
            if presence != self.last_presence
                && let Some(handle) = &self.handle
                && handle
                    .commands
                    .try_send(Command::Presence(presence.clone()))
                    .is_ok()
            {
                self.last_presence = presence;
            }
            self.presence_tick = Instant::now();
        }
    }
}
