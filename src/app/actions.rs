use super::{Action, Campfire};
use crate::call_states::{CallOutcome, CallTarget};
use crate::networking::room::{self, Command, Invite};
use crate::ui::controls;
use eframe::egui;
use std::time::Instant;

impl Campfire {
    pub(super) fn apply_actions(&mut self, context: &egui::Context) {
        for action in std::mem::take(&mut self.actions) {
            let result = (|| -> anyhow::Result<()> {
                match action {
                    Action::ConfirmContactRemoval { id, block } => {
                        self.contact_removal = Some((id, block))
                    }
                    Action::RemoveContact { id, block } => self.remove_contact(&id, block),
                    Action::UnblockContact(id) => {
                        self.settings.blocked_contacts.remove(&id);
                        self.status = "Контакт разблокирован. Для дружбы нужна новая заявка".into();
                        self.save_settings();
                    }
                    Action::ExportDiagnostics => {
                        let activation = self.effective_voice_activation();
                        let report = crate::diagnostics::DiagnosticReport::new(
                            crate::diagnostics::SessionSnapshot {
                                room_connected: self.room.id.is_some(),
                                saved_rooms_count: self.settings.rooms.len(),
                                saved_friends_count: self.settings.friends.len(),
                                online_friends_count: self
                                    .friend_online
                                    .values()
                                    .filter(|online| **online)
                                    .count(),
                                room_members_count: self.room.members.len(),
                                voice_members_count: self
                                    .room
                                    .members
                                    .iter()
                                    .filter(|member| member.presence.voice)
                                    .count(),
                                loaded_messages_count: self.chat.messages.len(),
                                active_downloads_count: self
                                    .chat
                                    .downloads
                                    .values()
                                    .filter(|progress| progress.snapshot().phase.active())
                                    .count(),
                                video_players_count: self.players.len(),
                            },
                            crate::diagnostics::AudioSnapshot {
                                voice_connected: self.call.in_voice,
                                microphone_muted: self.call.muted,
                                output_muted: self.call.deafened,
                                input_gain_percent: self.settings.microphone_gain_percent,
                                custom_input_device: !self.settings.input_device.is_empty(),
                                custom_output_device: !self.settings.output_device.is_empty(),
                                push_to_talk: self.settings.push_to_talk,
                                voice_activation_effective: activation.enabled,
                                activation_threshold_decibels: activation.threshold_decibels,
                                activation_release_milliseconds: activation.release_milliseconds,
                                local_microphone_check_active: self.microphone_check.is_some(),
                            },
                            crate::diagnostics::ScreenSnapshot {
                                sharing: self.sharing.is_some(),
                                system_audio_active: self.desktop_audio.is_some(),
                                configured_frames_per_second: self
                                    .settings
                                    .screen_frames_per_second,
                                configured_megabits_per_second: self
                                    .settings
                                    .screen_megabits_per_second,
                            },
                        );
                        self.diagnostic_report = Some(report.save(&self.paths.settings)?);
                        self.status = "Диагностика сохранена".into();
                    }
                    Action::Create => {
                        let name = self
                            .new_room_name
                            .trim()
                            .chars()
                            .take(60)
                            .collect::<String>();
                        anyhow::ensure!(!name.is_empty(), "Введи название комнаты");
                        self.connect(None, Some(name));
                    }
                    Action::Join => {
                        let invite = Invite::parse(&self.invite_input)?;
                        self.connect(Some(invite), None);
                    }
                    Action::SelectRoom(index) => {
                        if let Some(room) = self.settings.rooms.get(index) {
                            let invite = Invite::parse(&room.invite)?;
                            self.connect(Some(invite), None);
                        }
                    }
                    Action::LeaveRoom => self.leave_room(),
                    Action::JoinVoice => self.join_voice_channel()?,
                    Action::EndCall => self.end_call(),
                    Action::ToggleMute => {
                        self.microphone_check.take();
                        self.call.muted = !self.call.muted;
                    }
                    Action::ToggleDeafen => {
                        self.microphone_check.take();
                        self.call.deafened = !self.call.deafened;
                    }
                    Action::ShowShare => {
                        self.share_preview.take();
                        let (sender, receiver) = std::sync::mpsc::channel();
                        self.source_loading = Some(receiver);
                        self.sources.clear();
                        std::thread::spawn(move || {
                            let _ = sender.send(crate::media::screen::sources().map_err(|error| {
                                format!("Не удалось получить список экранов и окон: {error}")
                            }));
                        });
                        self.selected_source = 0;
                        self.share_dialog = true;
                    }
                    Action::PreviewShare => self.start_share_preview(),
                    Action::StartShare => self.start_share()?,
                    Action::StopShare => self.stop_share(),
                    Action::Watch(id) => self.watch_stream(id)?,
                    Action::StopWatch(id) => self.remove_view(&id),
                    Action::StreamMute(id) => {
                        let state = self.settings.stream_volumes.entry(id.clone()).or_default();
                        state.muted = !state.muted;
                        self.apply_stream_volume(&id);
                    }
                    Action::StreamVolume(id) => self.apply_stream_volume(&id),
                    Action::VoiceVolume(id) => {
                        let volume = self.settings.voice_volumes.get(&id).copied().unwrap_or(100);
                        if let Some(audio) = &self.call.audio {
                            audio.voice_volume(&id, volume);
                        }
                        self.settings_changed_at = Some(Instant::now());
                    }
                    Action::ToggleFavorite(id) => {
                        if !self.settings.favorite_friends.remove(&id) {
                            self.settings.favorite_friends.insert(id);
                        }
                        self.settings_changed_at = Some(Instant::now());
                    }
                    Action::ToggleFavoriteRoom(id) => {
                        if !self.settings.favorite_rooms.remove(&id) {
                            self.settings.favorite_rooms.insert(id);
                        }
                        self.settings_changed_at = Some(Instant::now());
                    }
                    Action::Focus(id) => {
                        if self.focus.as_deref() == Some(&id) {
                            self.focus = None;
                        } else {
                            self.focus = Some(id);
                        }
                    }
                    Action::JumpToMessage {
                        room_id,
                        message_id,
                    } => {
                        if self.room.id.as_ref() == Some(&room_id) {
                            if self.fullscreen {
                                self.fullscreen = false;
                                context.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            }
                            self.friends_page = false;
                            self.voice_page = false;
                            self.chat.message_scroll_target = Some(message_id.clone());
                            self.chat.message_highlight = Some((message_id, Instant::now()));
                        }
                    }
                    Action::ToggleFull => {
                        self.fullscreen = !self.fullscreen;
                        self.fullscreen_controls.reveal(Instant::now());
                        context
                            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                    }
                    Action::Attach => {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title("Отправить файл в комнату")
                            .pick_file()
                            && let Some(handle) = &self.room.handle
                        {
                            handle.commands.try_send(Command::Offer(path))?;
                            self.status = "Подготовка файла…".into();
                        }
                    }
                    Action::Send => self.send_message(),
                    Action::ReplyTo(reference) => {
                        if self.room.id.is_some() && self.room.handle.is_some() {
                            if reference.is_valid() {
                                self.chat.reply_to = Some(reference);
                                context.memory_mut(|memory| {
                                    memory.request_focus(egui::Id::new(controls::CHAT_COMPOSER_ID));
                                });
                            } else {
                                self.status = "Не удалось выбрать исходное сообщение".into();
                            }
                        }
                    }
                    Action::Reveal(path) => {
                        if let Some(parent) = path.parent() {
                            std::process::Command::new("explorer.exe")
                                .arg(parent)
                                .spawn()?;
                        }
                    }
                    Action::SteamName => {
                        self.settings.name = crate::steam::nickname().ok_or_else(|| {
                            anyhow::anyhow!("Не удалось найти ник Steam на этом компьютере")
                        })?;
                        self.save_settings();
                    }
                    Action::AddFriend(peer) => {
                        anyhow::ensure!(
                            !self.settings.blocks_room_peer(&peer),
                            "Сначала разблокируйте контакт в списке друзей"
                        );
                        use base64::Engine;
                        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD
                            .encode(rand::random::<[u8; 32]>());
                        let profile = self.own_contact(token.clone())?;
                        if let Some(handle) = &self.room.handle {
                            handle.commands.try_send(Command::FriendRequest {
                                peer: peer.clone(),
                                profile,
                            })?;
                            self.pending_friends.insert(peer, token);
                            self.status = "Запрос в друзья отправлен".into();
                        }
                    }
                    Action::AcceptFriend => {
                        if let Some((peer, profile)) = self.friend_request.take() {
                            anyhow::ensure!(
                                !self
                                    .settings
                                    .blocked_contacts
                                    .contains_key(&profile.address.id.to_string())
                                    && !self.settings.blocks_room_peer(&peer),
                                "Контакт заблокирован"
                            );
                            let own = self.own_contact(profile.token.clone())?;
                            if let Some(handle) = &self.room.handle {
                                handle
                                    .commands
                                    .try_send(Command::FriendAccepted { peer, profile: own })?;
                            }
                            self.store_friend(profile);
                        }
                    }
                    Action::DeclineFriend => {
                        if let Some((peer, _)) = self.friend_request.take()
                            && let Some(handle) = &self.room.handle
                        {
                            let _ = handle.commands.try_send(Command::FriendDeclined { peer });
                        }
                    }
                    Action::CallRoom => {
                        if self.call.queued_room_call.is_none()
                            && !self
                                .call
                                .outgoing_calls
                                .entries
                                .iter()
                                .any(|(target, call)| {
                                    matches!(target, CallTarget::RoomPeer(_)) && call.phase.active()
                                })
                        {
                            self.join_voice_channel()?;
                            if let Some(handle) = &self.room.handle {
                                let call_id = room::random_id();
                                handle.commands.try_send(Command::Ring {
                                    call_id: call_id.clone(),
                                })?;
                                self.call.queued_room_call = Some(call_id);
                            }
                        }
                    }
                    Action::CallFriend(id) => self.call_friend(id)?,
                    Action::CancelInvitation(target) => {
                        if let Some(signal) = self.call.outgoing_calls.cancel(&target) {
                            let _ = self.send_call_outcome(
                                &target,
                                Some(signal.call_id),
                                signal.outcome,
                            );
                        }
                        if let CallTarget::Contact(id) = &target
                            && self.call.pending_friend_call.as_ref() == Some(id)
                        {
                            self.call.pending_friend_call = None;
                            self.call.join_voice_when_ready = false;
                        }
                    }
                    Action::DismissInvitation(target) => {
                        if !self.call.outgoing_calls.active(&target) {
                            self.call.outgoing_calls.entries.remove(&target);
                        }
                    }
                    Action::AcceptCall => self.answer_call(CallOutcome::Accepted)?,
                    Action::DeclineCall => self.answer_call(CallOutcome::Declined)?,
                }
                Ok(())
            })();
            if let Err(error) = result {
                self.status = error.to_string();
            }
        }
    }
}
