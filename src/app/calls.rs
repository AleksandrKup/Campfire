use super::Campfire;
use crate::call_states::{CallOutcome, CallSignal, CallTarget};
use crate::networking::room::{self, Command, Invite};
use std::time::{Duration, Instant};

#[cfg(all(test, windows))]
mod tests;

pub(super) struct IncomingCall {
    pub(super) name: String,
    pub(super) voice_channel: crate::voice_channels::VoiceChannel,
    pub(super) invite: Option<Invite>,
    pub(super) target: CallTarget,
    pub(super) call_id: Option<String>,
    pub(super) expires: Instant,
}

pub(super) struct CallState {
    pub(super) selection: Option<super::call_selection::CallSelection>,
    pub(super) audio: Option<crate::media::audio::Audio>,
    pub(super) in_voice: bool,
    pub(super) voice_channel: crate::voice_channels::VoiceChannel,
    pub(super) muted: bool,
    pub(super) deafened: bool,
    pub(super) last_spoke: Instant,
    pub(super) incoming_call: Option<IncomingCall>,
    pub(super) ring_tick: Instant,
    pub(super) pending_friend_call: Option<String>,
    pub(super) outgoing_calls: crate::call_states::OutgoingCalls,
    cancelled_incoming: crate::call_states::CancelledIncomingCalls,
    pub(super) queued_room_call: Option<String>,
    pub(super) pending_voice_channel: Option<crate::voice_channels::VoiceChannel>,
    pub(super) talk_gate: crate::talk_shortcut::TalkGate,
}

impl CallState {
    pub(super) fn busy_for_incoming(&self, private_invitation: bool) -> bool {
        (self.in_voice && !private_invitation)
            || self.incoming_call.is_some()
            || self
                .outgoing_calls
                .entries
                .values()
                .any(|call| call.phase.active())
    }

    pub(super) fn new() -> Self {
        Self {
            selection: None,
            audio: None,
            in_voice: false,
            voice_channel: Default::default(),
            muted: false,
            deafened: false,
            last_spoke: Instant::now() - Duration::from_secs(1),
            incoming_call: None,
            ring_tick: Instant::now() - Duration::from_secs(5),
            pending_friend_call: None,
            outgoing_calls: crate::call_states::OutgoingCalls::default(),
            cancelled_incoming: crate::call_states::CancelledIncomingCalls::default(),
            queued_room_call: None,
            pending_voice_channel: None,
            talk_gate: crate::talk_shortcut::TalkGate::default(),
        }
    }
}

impl Campfire {
    pub(super) fn apply_audio_device_preferences(&mut self) {
        let Some(audio) = &mut self.call.audio else {
            return;
        };
        let mut changed = false;
        if audio.output_device_id() != self.settings.output_device {
            let previous = audio.output_device_id().to_owned();
            match audio.change_output(&self.settings.output_device) {
                Ok(()) => self.status = "Устройство вывода изменено".into(),
                Err(error) => {
                    self.settings.output_device = previous;
                    self.status = format!("Не удалось сменить устройство вывода: {error:#}");
                }
            }
            changed = true;
        }
        if self.call.in_voice
            && (!self.call.muted || audio.input_device_id().is_some())
            && audio.input_device_id() != Some(self.settings.input_device.as_str())
            && let Some(handle) = &self.room.handle
        {
            let previous = audio.input_device_id().map(str::to_owned);
            match audio.microphone(
                handle.audio.capture_sender(),
                &self.settings.input_device,
                true,
            ) {
                Ok(()) => self.status = "Микрофон изменён".into(),
                Err(error) => {
                    if let Some(previous) = previous {
                        self.settings.input_device = previous;
                    } else {
                        // Retain the requested input and wait for an explicit retry.
                        self.call.muted = true;
                    }
                    self.status = format!("Не удалось сменить микрофон: {error:#}");
                }
            }
            changed = true;
        }
        if changed {
            self.settings_changed_at = Some(Instant::now());
        }
    }

    pub(super) fn ensure_audio_output(&mut self) -> anyhow::Result<()> {
        if self.call.audio.is_none() {
            self.call.audio = Some(crate::media::audio::Audio::open(
                &self.settings.output_device,
            )?);
        }
        if let Some(audio) = &self.call.audio {
            audio.microphone_gain(self.settings.microphone_gain_percent);
            audio.set_echo_cancellation(self.settings.echo_cancellation);
            audio.set_capture_effects(self.capture_effects());
            audio.set_voice_activation(self.effective_voice_activation());
        }
        Ok(())
    }

    pub(super) fn open_microphone_if_needed(&mut self) -> anyhow::Result<()> {
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Сначала войди в комнату"))?;
        let audio = self
            .call
            .audio
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Звуковой вывод не подключён"))?;
        if audio.input_device_id() != Some(self.settings.input_device.as_str()) {
            audio.microphone(
                handle.audio.capture_sender(),
                &self.settings.input_device,
                true,
            )?;
        }
        Ok(())
    }

    pub(super) fn join_voice_channel(&mut self) -> anyhow::Result<()> {
        self.microphone_check.take();
        if self.call.in_voice {
            self.voice_page = true;
            self.friends_page = false;
            return Ok(());
        }
        self.ensure_audio_output()?;
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Сначала войди в комнату"))?;
        self.call
            .audio
            .as_ref()
            .unwrap()
            .deafened
            .store(self.call.deafened, std::sync::atomic::Ordering::Relaxed);
        self.call
            .audio
            .as_mut()
            .unwrap()
            .receive_voice_from(&handle.audio_events, &self.settings.voice_volumes);
        handle.audio.select_channel(Some(self.call.voice_channel));
        let sender = handle.audio.capture_sender();
        if let Err(error) = self.call.audio.as_mut().unwrap().microphone(
            sender,
            &self.settings.input_device,
            !self.call.muted,
        ) {
            handle.audio.select_channel(None);
            self.call.audio.as_mut().unwrap().stop_receiving_voice();
            return Err(error);
        }
        self.call.in_voice = true;
        self.voice_page = true;
        self.friends_page = false;
        Ok(())
    }

    pub(super) fn end_call(&mut self) {
        self.microphone_check.take();
        self.cancel_pending_invitations();
        self.call.talk_gate = crate::talk_shortcut::TalkGate::default();
        self.stop_share();
        self.call.in_voice = false;
        if let Some(handle) = &self.room.handle {
            handle.audio.select_channel(None);
            if let Some(audio) = &mut self.call.audio {
                let _ = audio.microphone(
                    handle.audio.capture_sender(),
                    &self.settings.input_device,
                    false,
                );
            }
        }
        let ids = self.players.keys().cloned().collect::<Vec<_>>();
        for id in ids {
            self.remove_view(&id);
        }
        self.call.audio.take();
        self.focus = None;
        if self.fullscreen {
            self.fullscreen = false;
            self.context
                .send_viewport_cmd(eframe::egui::ViewportCommand::Fullscreen(false));
        }
        self.voice_page = false;
    }

    pub(super) fn send_call_outcome(
        &self,
        target: &CallTarget,
        call_id: Option<String>,
        outcome: CallOutcome,
    ) -> anyhow::Result<()> {
        let signal = call_id.map(|call_id| CallSignal { call_id, outcome });
        match target {
            CallTarget::Contact(friend) => {
                self.contacts
                    .commands
                    .try_send(crate::networking::contacts::Command::Answer {
                        friend: friend.clone(),
                        accepted: outcome == CallOutcome::Accepted,
                        signal,
                    })?
            }
            CallTarget::RoomPeer(peer) => {
                if let Some(signal) = signal
                    && let Some(handle) = &self.room.handle
                {
                    handle.commands.try_send(Command::CallSignal {
                        peer: peer.clone(),
                        signal,
                    })?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn cancel_pending_invitations(&mut self) {
        if let Some(audio) = &self.call.audio {
            audio.remove_peer("__ring");
        }
        let targets = self
            .call
            .outgoing_calls
            .entries
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for target in targets {
            if let Some(signal) = self.call.outgoing_calls.cancel(&target) {
                let _ = self.send_call_outcome(&target, Some(signal.call_id), signal.outcome);
            }
        }
        self.call.outgoing_calls.entries.clear();
        if let Some(call) = self.call.incoming_call.take() {
            let _ = self.send_call_outcome(&call.target, call.call_id, CallOutcome::Declined);
        }
        self.call.pending_friend_call = None;
        self.call.pending_voice_channel = None;
        self.call.queued_room_call = None;
        self.call.selection = None;
    }

    pub(super) fn answer_call(&mut self, outcome: CallOutcome) -> anyhow::Result<()> {
        let Some(call) = self.call.incoming_call.take() else {
            return Ok(());
        };
        if outcome == CallOutcome::Expired {
            self.record_missed_call(&call, crate::missed_calls::MissedReason::Expired);
        }
        if let Some(audio) = &self.call.audio {
            audio.remove_peer("__ring");
        }
        if let Err(error) = self.send_call_outcome(&call.target, call.call_id.clone(), outcome) {
            self.status = error.to_string();
        }
        if outcome == CallOutcome::Accepted {
            self.missed_calls_dialog = false;
            if let Some(invite) = call.invite
                && self.room.id.as_ref() != Some(&invite.room_id())
            {
                self.connect(Some(invite), None);
                self.call.pending_voice_channel = Some(call.voice_channel);
            } else {
                self.select_voice_channel(call.voice_channel)?;
            }
        }
        Ok(())
    }

    pub(super) fn receive_call(
        &mut self,
        target: CallTarget,
        name: String,
        invite: Option<Invite>,
        call_id: Option<String>,
        voice_channel: crate::voice_channels::VoiceChannel,
    ) {
        let denied = match &target {
            CallTarget::Contact(identity) => !self.settings.accepts_contact(identity),
            CallTarget::RoomPeer(peer) => self.settings.blocks_room_peer(peer),
        };
        if denied {
            return;
        }
        if let Some(id) = &call_id
            && (self.settings.missed_calls.contains(&target, id)
                || self
                    .call
                    .cancelled_incoming
                    .contains(&target, id, Instant::now()))
        {
            return;
        }
        if self.call.in_voice
            && self.call.voice_channel == voice_channel
            && invite
                .as_ref()
                .is_none_or(|invite| self.room.id.as_ref() == Some(&invite.room_id()))
        {
            let _ = self.send_call_outcome(&target, call_id, CallOutcome::Accepted);
            return;
        }
        if let Some(current) = &self.call.incoming_call
            && current.target == target
            && current.call_id == call_id
        {
            return;
        }
        let private_invitation = invite
            .as_ref()
            .is_some_and(|invite| invite.private_call_members.is_some());
        if self.call.busy_for_incoming(private_invitation) {
            let _ = self.send_call_outcome(&target, call_id, CallOutcome::Busy);
            return;
        }
        self.notify_incoming_call(&name);
        self.call.incoming_call = Some(IncomingCall {
            name,
            voice_channel,
            invite,
            target,
            call_id,
            expires: Instant::now() + Duration::from_secs(30),
        });
        self.call.ring_tick = Instant::now() - Duration::from_secs(5);
    }

    pub(super) fn receive_call_answer(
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
            self.call.cancelled_incoming.remember(
                target.clone(),
                signal.call_id.clone(),
                Instant::now(),
            );
            if self.call.incoming_call.as_ref().is_some_and(|call| {
                call.target == target && call.call_id.as_ref() == Some(&signal.call_id)
            }) && let Some(call) = self.call.incoming_call.take()
            {
                let reason = if signal.outcome == CallOutcome::Cancelled {
                    crate::missed_calls::MissedReason::CallerEnded
                } else {
                    crate::missed_calls::MissedReason::Expired
                };
                self.record_missed_call(&call, reason);
                if let Some(audio) = &self.call.audio {
                    audio.remove_peer("__ring");
                }
            }
        }
        self.call
            .outgoing_calls
            .answer(&target, signal.as_ref(), accepted);
    }

    pub(super) fn clear_disconnected_incoming(&mut self, target: &CallTarget) {
        if self
            .call
            .incoming_call
            .as_ref()
            .is_some_and(|call| &call.target == target)
            && let Some(call) = self.call.incoming_call.take()
        {
            self.record_missed_call(&call, crate::missed_calls::MissedReason::Disconnected);
            if let Some(call_id) = call.call_id {
                self.call
                    .cancelled_incoming
                    .remember(target.clone(), call_id, Instant::now());
            }
            if let Some(audio) = &self.call.audio {
                audio.remove_peer("__ring");
            }
        }
    }

    fn record_missed_call(
        &mut self,
        call: &IncomingCall,
        reason: crate::missed_calls::MissedReason,
    ) {
        if self.settings.missed_calls.record(
            &call.target,
            call.call_id.as_deref(),
            &call.name,
            room::timestamp(),
            reason,
        ) {
            self.settings_changed_at = Some(Instant::now());
        }
    }

    pub(super) fn send_friend_invitation(&mut self, friend: &str) -> anyhow::Result<()> {
        let target = CallTarget::Contact(friend.into());
        let Some(call) = self
            .call
            .outgoing_calls
            .entries
            .get(&target)
            .filter(|call| call.phase.active())
        else {
            return Ok(());
        };
        let call_id = call.call_id.clone();
        let invite = Invite::parse(&self.room.invite_output)?;
        if let Err(error) =
            self.contacts
                .commands
                .try_send(crate::networking::contacts::Command::Call {
                    friend: friend.into(),
                    invite: Box::new(invite),
                    channel: self.call.voice_channel,
                    call_id: Some(call_id.clone()),
                })
        {
            self.call.outgoing_calls.failed(&target, &call_id);
            return Err(error.into());
        }
        Ok(())
    }

    pub(super) fn call_friend(&mut self, id: String) -> anyhow::Result<()> {
        self.ensure_private_call_recipient(&id)?;
        let friend = self
            .settings
            .friends
            .iter()
            .find(|friend| friend.address.id.to_string() == id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Друг не найден"))?;
        if let Some(channel) = self
            .room
            .members
            .iter()
            .find(|member| {
                member.address.id.to_string() == friend.room_peer && member.presence.voice
            })
            .and_then(|member| member.presence.voice_channel)
        {
            return self.select_voice_channel(channel);
        }
        let target = CallTarget::Contact(id.clone());
        if self.call.outgoing_calls.active(&target) {
            self.voice_page = true;
            return Ok(());
        }
        anyhow::ensure!(
            self.friend_online.get(&id) == Some(&true),
            "Друг сейчас не в сети"
        );
        anyhow::ensure!(
            self.call.pending_friend_call.is_none(),
            "Комната для звонка ещё подключается"
        );
        let call_id = room::random_id();
        if self.room.id.is_none() {
            self.connect(None, Some(format!("Звонок с {}", friend.name)));
            self.call
                .outgoing_calls
                .start(target, friend.name, call_id, Instant::now(), None);
            self.call.pending_friend_call = Some(id);
            self.call.pending_voice_channel = Some(crate::voice_channels::VoiceChannel::General);
        } else {
            self.join_voice_channel()?;
            self.call
                .outgoing_calls
                .start(target, friend.name, call_id, Instant::now(), None);
            if matches!(
                self.room.router_mapping_status,
                Some(room::PortMappingStatus::Pending)
            ) {
                self.call.pending_friend_call = Some(id);
            } else {
                self.send_friend_invitation(&id)?;
            }
        }
        Ok(())
    }

    pub(super) fn effective_voice_activation(
        &self,
    ) -> crate::media::voice_activation::VoiceActivation {
        let mut activation = self.settings.voice_activation;
        activation.enabled &= !self.settings.push_to_talk;
        activation
    }
}
