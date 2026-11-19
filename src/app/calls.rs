use super::{Campfire, IncomingCall};
use crate::call_states::{CallOutcome, CallSignal, CallTarget};
use crate::networking::room::{self, Command, Invite};
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn apply_audio_device_preferences(&mut self) {
        let Some(audio) = &mut self.audio else { return };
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
        if self.in_voice
            && audio.input_device_id() != Some(self.settings.input_device.as_str())
            && let Some(handle) = &self.handle
        {
            let previous = audio.input_device_id().unwrap_or_default().to_owned();
            match audio.microphone(handle.audio.clone(), &self.settings.input_device, true) {
                Ok(()) => self.status = "Микрофон изменён".into(),
                Err(error) => {
                    self.settings.input_device = previous;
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
        if self.audio.is_none() {
            self.audio = Some(crate::media::audio::Audio::open(
                &self.settings.output_device,
            )?);
        }
        if let Some(audio) = &self.audio {
            audio.microphone_gain(self.settings.microphone_gain_percent);
            audio.set_voice_activation(self.effective_voice_activation());
        }
        Ok(())
    }

    pub(super) fn join_voice_channel(&mut self) -> anyhow::Result<()> {
        self.microphone_check.take();
        if self.in_voice {
            self.voice_page = true;
            self.friends_page = false;
            return Ok(());
        }
        self.ensure_audio_output()?;
        let sender = self
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Сначала войди в комнату"))?
            .audio
            .clone();
        self.audio
            .as_mut()
            .unwrap()
            .microphone(sender, &self.settings.input_device, true)?;
        self.in_voice = true;
        self.voice_page = true;
        self.friends_page = false;
        Ok(())
    }

    pub(super) fn end_call(&mut self) {
        self.microphone_check.take();
        self.cancel_pending_invitations();
        self.talk_gate = crate::talk_shortcut::TalkGate::default();
        self.stop_share();
        self.in_voice = false;
        if let (Some(audio), Some(handle)) = (&mut self.audio, &self.handle) {
            let _ = audio.microphone(handle.audio.clone(), &self.settings.input_device, false);
        }
        let ids = self.players.keys().cloned().collect::<Vec<_>>();
        for id in ids {
            self.remove_view(&id);
        }
        self.audio.take();
        self.focus = None;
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
                    && let Some(handle) = &self.handle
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

    fn cancel_pending_invitations(&mut self) {
        let targets = self
            .outgoing_calls
            .entries
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for target in targets {
            if let Some(signal) = self.outgoing_calls.cancel(&target) {
                let _ = self.send_call_outcome(&target, Some(signal.call_id), signal.outcome);
            }
        }
        self.outgoing_calls.entries.clear();
        if let Some(call) = self.incoming_call.take() {
            let _ = self.send_call_outcome(&call.target, call.call_id, CallOutcome::Declined);
        }
        self.pending_friend_call = None;
        self.join_voice_when_ready = false;
        self.queued_room_call = None;
    }

    pub(super) fn answer_call(&mut self, outcome: CallOutcome) -> anyhow::Result<()> {
        let Some(call) = self.incoming_call.take() else {
            return Ok(());
        };
        if outcome == CallOutcome::Expired {
            self.record_missed_call(&call, crate::missed_calls::MissedReason::Expired);
        }
        if let Some(audio) = &self.audio {
            audio.remove_peer("__ring");
        }
        if let Err(error) = self.send_call_outcome(&call.target, call.call_id.clone(), outcome) {
            self.status = error.to_string();
        }
        if outcome == CallOutcome::Accepted {
            self.missed_calls_dialog = false;
            if let Some(invite) = call.invite
                && self.room_id.as_ref() != Some(&invite.room_id())
            {
                self.connect(Some(invite), None);
                self.join_voice_when_ready = true;
            } else {
                self.join_voice_channel()?;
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
    ) {
        if let Some(id) = &call_id
            && (self.settings.missed_calls.contains(&target, id)
                || self
                    .cancelled_incoming
                    .contains(&target, id, Instant::now()))
        {
            return;
        }
        if self.in_voice
            && invite
                .as_ref()
                .is_none_or(|invite| self.room_id.as_ref() == Some(&invite.room_id()))
        {
            let _ = self.send_call_outcome(&target, call_id, CallOutcome::Accepted);
            return;
        }
        if let Some(current) = &self.incoming_call
            && current.target == target
            && current.call_id == call_id
        {
            return;
        }
        if self.in_voice
            || self.incoming_call.is_some()
            || self
                .outgoing_calls
                .entries
                .values()
                .any(|call| call.phase.active())
        {
            let _ = self.send_call_outcome(&target, call_id, CallOutcome::Busy);
            return;
        }
        self.incoming_call = Some(IncomingCall {
            name,
            invite,
            target,
            call_id,
            expires: Instant::now() + Duration::from_secs(30),
        });
        self.ring_tick = Instant::now() - Duration::from_secs(5);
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
            self.cancelled_incoming.remember(
                target.clone(),
                signal.call_id.clone(),
                Instant::now(),
            );
            if self.incoming_call.as_ref().is_some_and(|call| {
                call.target == target && call.call_id.as_ref() == Some(&signal.call_id)
            }) && let Some(call) = self.incoming_call.take()
            {
                let reason = if signal.outcome == CallOutcome::Cancelled {
                    crate::missed_calls::MissedReason::CallerEnded
                } else {
                    crate::missed_calls::MissedReason::Expired
                };
                self.record_missed_call(&call, reason);
                if let Some(audio) = &self.audio {
                    audio.remove_peer("__ring");
                }
            }
        }
        self.outgoing_calls
            .answer(&target, signal.as_ref(), accepted);
    }

    pub(super) fn clear_disconnected_incoming(&mut self, target: &CallTarget) {
        if self
            .incoming_call
            .as_ref()
            .is_some_and(|call| &call.target == target)
            && let Some(call) = self.incoming_call.take()
        {
            self.record_missed_call(&call, crate::missed_calls::MissedReason::Disconnected);
            if let Some(call_id) = call.call_id {
                self.cancelled_incoming
                    .remember(target.clone(), call_id, Instant::now());
            }
            if let Some(audio) = &self.audio {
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
            .outgoing_calls
            .entries
            .get(&target)
            .filter(|call| call.phase.active())
        else {
            return Ok(());
        };
        let call_id = call.call_id.clone();
        let invite = Invite::parse(&self.invite_output)?;
        if let Err(error) =
            self.contacts
                .commands
                .try_send(crate::networking::contacts::Command::Call {
                    friend: friend.into(),
                    invite,
                    call_id: Some(call_id.clone()),
                })
        {
            self.outgoing_calls.failed(&target, &call_id);
            return Err(error.into());
        }
        Ok(())
    }

    pub(super) fn call_friend(&mut self, id: String) -> anyhow::Result<()> {
        let friend = self
            .settings
            .friends
            .iter()
            .find(|friend| friend.address.id.to_string() == id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Друг не найден"))?;
        if self.members.iter().any(|member| {
            member.address.id.to_string() == friend.room_peer && member.presence.voice
        }) {
            return self.join_voice_channel();
        }
        let target = CallTarget::Contact(id.clone());
        if self.outgoing_calls.active(&target) {
            self.voice_page = true;
            return Ok(());
        }
        anyhow::ensure!(
            self.friend_online.get(&id) == Some(&true),
            "Друг сейчас не в сети"
        );
        anyhow::ensure!(
            self.pending_friend_call.is_none(),
            "Комната для звонка ещё подключается"
        );
        let call_id = room::random_id();
        if self.room_id.is_none() {
            self.connect(None, Some(format!("Звонок с {}", friend.name)));
            self.outgoing_calls
                .start(target, friend.name, call_id, Instant::now(), None);
            self.pending_friend_call = Some(id);
            self.join_voice_when_ready = true;
        } else {
            self.join_voice_channel()?;
            self.outgoing_calls
                .start(target, friend.name, call_id, Instant::now(), None);
            self.send_friend_invitation(&id)?;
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
