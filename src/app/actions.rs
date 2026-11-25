use super::{Action, Campfire};
use crate::call_states::{CallOutcome, CallTarget};
use crate::localization::tr;
use crate::networking::room::Invite;
use crate::ui::controls;
use eframe::egui;
use std::time::Instant;

impl Campfire {
    pub(super) fn toggle_microphone(&mut self) {
        self.microphone_check.take();
        if self.call.muted
            && self.call.in_voice
            && let Err(error) = self.open_microphone_if_needed()
        {
            self.status = tr!(could_not_enable_microphone, error = error);
            return;
        }
        self.call.muted = !self.call.muted;
    }

    pub(super) fn toggle_output(&mut self) {
        self.microphone_check.take();
        self.call.deafened = !self.call.deafened;
        if let Some(audio) = &self.call.audio {
            audio
                .deafened
                .store(self.call.deafened, std::sync::atomic::Ordering::Relaxed);
        }
    }
    pub(super) fn apply_actions(&mut self, context: &egui::Context) {
        for action in std::mem::take(&mut self.actions) {
            let result = (|| -> anyhow::Result<()> {
                match action {
                    Action::SetHistoryRetention(period) => {
                        self.set_history_retention(period)?;
                    }
                    Action::RunHistoryCleanup => self.history_retention.run_now(),
                    Action::ConfirmContactRemoval { id, block } => {
                        self.contact_removal = Some((id, block))
                    }
                    Action::RemoveContact { id, block } => self.remove_contact(&id, block),
                    Action::UnblockContact(id) => {
                        self.settings.blocked_contacts.remove(&id);
                        self.status =
                            tr!(contact_unblocked_a_new_friend_request_is_required).into();
                        self.save_settings();
                    }
                    Action::SetMessagePinned {
                        room_id,
                        key,
                        pinned,
                    } => {
                        self.set_message_pinned(&room_id, key, pinned)?;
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
                                configured_encoder: self.settings.screen_encoder,
                                active_encoder: self
                                    .sharing
                                    .as_ref()
                                    .and_then(|sharing| sharing.stats.encoder_name()),
                                sharing: self.sharing.is_some(),
                                system_audio_active: self.desktop_audio.is_some(),
                                configured_frames_per_second: self
                                    .settings
                                    .screen_frames_per_second,
                                configured_megabits_per_second: self
                                    .settings
                                    .screen_bitrate_limit(),
                                configured_minimum_mbps: self.settings.screen_minimum_mbps,
                            },
                        );
                        self.diagnostic_report = Some(report.save(&self.paths.settings)?);
                        self.status = tr!(diagnostics_saved).into();
                    }
                    Action::Create => {
                        let name = self
                            .new_room_name
                            .trim()
                            .chars()
                            .take(60)
                            .collect::<String>();
                        anyhow::ensure!(!name.is_empty(), tr!(enter_a_room_name));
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
                    Action::RemoveSavedRoom(room_id) => self.remove_saved_room(&room_id),
                    Action::PrepareOrganizerInvitation => {
                        self.room
                            .handle
                            .as_ref()
                            .ok_or_else(|| anyhow::anyhow!(tr!(join_a_room_first)))?
                            .commands
                            .try_send(
                                crate::networking::room::Command::PrepareOrganizerInvitation,
                            )?;
                    }
                    Action::SetAdmissionDelegation {
                        room_id,
                        member,
                        may_admit,
                    } => {
                        anyhow::ensure!(
                            self.room.id.as_deref() == Some(room_id.as_str())
                                && self.is_room_creator()
                                && !self.room.private_call,
                            tr!(the_current_shared_room_s_owner_manages_permissions)
                        );
                        self.room
                            .handle
                            .as_ref()
                            .ok_or_else(|| anyhow::anyhow!(tr!(join_a_room_first)))?
                            .commands
                            .try_send(crate::networking::room::Command::SetAdmissionDelegation {
                                member,
                                may_admit,
                            })?;
                    }
                    Action::SetSharedPin {
                        room_id,
                        key,
                        pinned,
                    } => {
                        anyhow::ensure!(
                            self.room.id.as_deref() == Some(room_id.as_str())
                                && self.chat.history_room.as_deref() == Some(room_id.as_str())
                                && self.is_room_creator(),
                            tr!(the_current_room_s_owner_manages_shared_pins)
                        );
                        if pinned {
                            anyhow::ensure!(
                                self.chat
                                    .messages
                                    .iter()
                                    .any(|message| key.matches(message) && !message.is_deleted()),
                                tr!(message_missing_or_deleted)
                            );
                        }
                        self.room
                            .handle
                            .as_ref()
                            .ok_or_else(|| anyhow::anyhow!(tr!(join_a_room_first)))?
                            .commands
                            .try_send(crate::networking::room::Command::SetSharedPin {
                                key,
                                pinned,
                            })?;
                    }
                    Action::SetMemberAccess { member, revoked } => {
                        self.room
                            .handle
                            .as_ref()
                            .ok_or_else(|| anyhow::anyhow!(tr!(join_a_room_first)))?
                            .commands
                            .try_send(crate::networking::room::Command::SetMemberAccess {
                                member,
                                revoked,
                            })?;
                        self.status = tr!(updating_room_access).into();
                    }
                    Action::LeaveRoom => {
                        self.cancel_pending_room();
                        self.leave_room();
                    }
                    Action::JoinVoice => self.join_voice_channel()?,
                    Action::EndCall => {
                        if self.room.private_call {
                            self.leave_room();
                        } else {
                            self.end_call();
                        }
                    }
                    Action::ToggleMute => {
                        self.toggle_microphone();
                    }
                    Action::ToggleDeafen => {
                        self.toggle_output();
                    }
                    Action::ShowShare => {
                        self.share_preview.take();
                        let (sender, receiver) = std::sync::mpsc::channel();
                        self.source_loading = Some(receiver);
                        self.sources.clear();
                        std::thread::spawn(move || {
                            let _ = sender.send(crate::media::screen::sources().map_err(|error| {
                                tr!(could_not_list_screens_and_windows, error = error)
                            }));
                        });
                        self.selected_source = 0;
                        self.share_dialog = true;
                    }
                    Action::PreviewShare => self.start_share_preview(),
                    Action::StartShare => self.start_share()?,
                    Action::StopShare => self.stop_share(),
                    Action::ToggleOwnStream => {
                        self.settings.hide_own_stream = !self.settings.hide_own_stream;
                        self.update_own_stream_player();
                        self.settings_changed_at = Some(Instant::now());
                    }
                    Action::Watch(id) => self.watch_stream(id)?,
                    Action::StopWatch(id) => self.remove_view(&id),
                    Action::OpenStreamWindow(id) => self.open_stream_window(context, id)?,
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
                    Action::EditMessage { room_id, key } => {
                        self.begin_message_edit(room_id, key)?
                    }
                    Action::DeleteMessage { room_id, key } => {
                        self.begin_message_delete(room_id, key)?
                    }
                    Action::SubmitMessageChange {
                        room_id,
                        key,
                        operation,
                    } => {
                        if let Err(error) = self.submit_message_change(room_id, key, operation) {
                            self.message_changes.dialog_error(&error.to_string());
                            return Err(error);
                        }
                    }
                    Action::SetReaction { room_id, change } => {
                        self.set_message_reaction(&room_id, change)?
                    }
                    Action::JumpToMessage {
                        room_id,
                        message_key,
                    } => {
                        if self.room.id.as_ref() == Some(&room_id) {
                            if self.fullscreen {
                                self.fullscreen = false;
                                context.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                            }
                            self.friends_page = false;
                            self.voice_page = false;
                            self.settings.show_call_chat = true;
                            self.chat.message_scroll_target = Some(message_key.clone());
                            self.chat.message_highlight = Some((message_key, Instant::now()));
                        }
                    }
                    Action::ToggleGameOverlay => self.toggle_game_overlay(),
                    Action::ToggleFull => {
                        self.fullscreen = !self.fullscreen;
                        self.fullscreen_controls.reveal(Instant::now());
                        context
                            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                    }
                    Action::ToggleCallChat => {
                        self.settings.show_call_chat = !self.settings.show_call_chat;
                        self.save_settings();
                    }
                    Action::Attach => self.choose_attachments(context)?,
                    #[cfg(windows)]
                    Action::PasteRoomImage => self.paste_room_image(context)?,
                    Action::Send => self.send_message(),
                    Action::MarkRoomRead(room_id) => self.mark_room_read(&room_id),
                    Action::MarkChannelRead { room_id, channel } => {
                        self.mark_channel_read(&room_id, channel)
                    }
                    Action::SelectTextChannel(channel) => self.select_text_channel(channel),
                    Action::SelectVoiceChannel(channel) => self.select_voice_channel(channel)?,
                    Action::ReplyTo(reference) => {
                        if self.room.id.is_some() && self.room.handle.is_some() {
                            if reference.is_valid() {
                                self.chat.reply_to = Some(reference);
                                context.memory_mut(|memory| {
                                    memory.request_focus(egui::Id::new(controls::CHAT_COMPOSER_ID));
                                });
                            } else {
                                self.status = tr!(could_not_select_the_original_message).into();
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
                            anyhow::anyhow!(tr!(no_steam_nickname_found_on_this_pc))
                        })?;
                        self.save_settings();
                    }
                    Action::AddFriend(peer) => self.start_friend_request(&peer)?,
                    Action::AcceptFriend => self.decide_friend_request(true)?,
                    Action::DeclineFriend => self.decide_friend_request(false)?,
                    Action::ShowFriendRequest(id) => self.friend_request = Some(id),
                    Action::CancelFriendRequest(id) => self.cancel_friend_request(&id),
                    Action::CallRoom => self.open_call_selection(),
                    Action::StartSelectedCall { room_id, targets } => {
                        self.start_selected_call(&room_id, targets)?
                    }
                    Action::CallFriend(id) => self.call_friend(id)?,
                    Action::PrivateCall(friends) => self.start_private_call(friends)?,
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
                            self.call.pending_voice_channel = None;
                        }
                        if self.room.private_call
                            && self.room.members.len() <= 1
                            && self
                                .call
                                .outgoing_calls
                                .entries
                                .values()
                                .all(|call| !call.phase.active())
                        {
                            self.leave_room();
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
