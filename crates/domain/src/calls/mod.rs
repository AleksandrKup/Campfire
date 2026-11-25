//! Invitation states for direct and room calls.

use crate::voice_channels::VoiceChannel;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

pub mod missed;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallTarget {
    Contact(String),
    RoomPeer(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallOutcome {
    Ringing,
    Accepted,
    Declined,
    Busy,
    Expired,
    Cancelled,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    Cancelled,
    Declined,
    TimedOut,
    Unavailable,
    Alone,
}

pub struct IncomingCall {
    pub channel: VoiceChannel,
    pub same_room: bool,
    pub private_call: bool,
}

pub enum InvitationState {
    Idle,
    Duplicate,
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncomingDecision {
    Accept,
    IgnoreDuplicate,
    Busy,
    Open { replaces_voice: bool },
}

impl IncomingCall {
    /// Decide how to handle an authenticated invitation using the current call state.
    pub fn decide(
        &self,
        joined_channel: Option<VoiceChannel>,
        invitation_state: impl FnOnce() -> InvitationState,
    ) -> IncomingDecision {
        if self.same_room && joined_channel == Some(self.channel) {
            return IncomingDecision::Accept;
        }
        match invitation_state() {
            InvitationState::Duplicate => IncomingDecision::IgnoreDuplicate,
            InvitationState::Busy => IncomingDecision::Busy,
            InvitationState::Idle if joined_channel.is_some() && !self.private_call => {
                IncomingDecision::Busy
            }
            InvitationState::Idle => IncomingDecision::Open {
                replaces_voice: joined_channel.is_some() && !self.same_room,
            },
        }
    }
}

/// Correlates a structured reply with the invitation that started the call.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CallSignal {
    pub call_id: String,
    pub outcome: CallOutcome,
}
impl CallSignal {
    pub fn is_valid(&self) -> bool {
        self.outcome != CallOutcome::Unknown
            && self.call_id.len() == 22
            && self
                .call_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPhase {
    Preparing,
    Ringing,
    Accepted,
    Declined,
    Busy,
    Expired,
    Cancelled,
    Unreachable,
}
impl CallPhase {
    pub fn active(self) -> bool {
        matches!(self, Self::Preparing | Self::Ringing)
    }
}
pub struct OutgoingCall {
    pub call_id: String,
    pub name: String,
    pub phase: CallPhase,
    structured_peer: Option<bool>,
    deadline: Instant,
}
#[derive(Default)]
pub struct OutgoingCalls {
    entries: BTreeMap<CallTarget, OutgoingCall>,
}
impl OutgoingCalls {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&CallTarget, &OutgoingCall)> {
        self.entries.iter()
    }

    pub fn get(&self, target: &CallTarget) -> Option<&OutgoingCall> {
        self.entries.get(target)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn has_active(&self) -> bool {
        self.entries.values().any(|call| call.phase.active())
    }

    /// Decide how a private call ends once every peer has finished answering.
    pub fn private_call_end_reason(&self) -> Option<EndReason> {
        if self.is_empty()
            || self
                .entries
                .values()
                .any(|call| call.phase.active() || call.phase == CallPhase::Accepted)
        {
            return None;
        }
        if self
            .entries
            .values()
            .all(|call| call.phase == CallPhase::Declined)
        {
            return Some(EndReason::Declined);
        }
        if self
            .entries
            .values()
            .any(|call| call.phase == CallPhase::Expired)
        {
            return Some(EndReason::TimedOut);
        }
        Some(EndReason::Unavailable)
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.entries
            .values()
            .filter(|call| call.phase.active())
            .map(|call| call.deadline)
            .min()
    }

    pub fn dismiss(&mut self, target: &CallTarget) {
        if !self.active(target) {
            self.entries.remove(target);
        }
    }

    /// Clear outgoing invitations and return cancellation signals for active
    /// invitations with structured signalling.
    pub fn cancel_all(&mut self) -> impl Iterator<Item = (CallTarget, CallSignal)> + use<> {
        std::mem::take(&mut self.entries)
            .into_iter()
            .filter_map(|(target, call)| {
                (call.phase.active() && call.structured_peer == Some(true)).then_some((
                    target,
                    CallSignal {
                        call_id: call.call_id,
                        outcome: CallOutcome::Cancelled,
                    },
                ))
            })
    }

    pub fn start(
        &mut self,
        target: CallTarget,
        name: String,
        call_id: String,
        now: Instant,
        structured_peer: Option<bool>,
    ) -> bool {
        if self
            .entries
            .get(&target)
            .is_some_and(|call| call.phase.active())
        {
            return false;
        }
        self.entries.insert(
            target,
            OutgoingCall {
                call_id,
                name,
                phase: CallPhase::Preparing,
                structured_peer,
                deadline: now + Duration::from_secs(30),
            },
        );
        true
    }
    pub fn delivered(
        &mut self,
        target: &CallTarget,
        call_id: &str,
        structured: bool,
    ) -> Option<CallSignal> {
        let Some(call) = self
            .entries
            .get_mut(target)
            .filter(|call| call.call_id == call_id)
        else {
            return structured.then(|| CallSignal {
                call_id: call_id.into(),
                outcome: CallOutcome::Cancelled,
            });
        };
        call.structured_peer = Some(structured);
        if call.phase == CallPhase::Preparing {
            call.phase = CallPhase::Ringing;
        }
        if structured {
            let outcome = match call.phase {
                CallPhase::Cancelled => Some(CallOutcome::Cancelled),
                CallPhase::Expired => Some(CallOutcome::Expired),
                _ => None,
            };
            return outcome.map(|outcome| CallSignal {
                call_id: call.call_id.clone(),
                outcome,
            });
        }
        None
    }
    /// Apply a matching reply while the invitation is active. Consult the
    /// caller's clock only after rejecting stale or unrelated replies.
    pub fn answer(
        &mut self,
        target: &CallTarget,
        signal: Option<&CallSignal>,
        legacy_accepted: bool,
        now: impl FnOnce() -> Instant,
    ) {
        let Some(call) = self.entries.get_mut(target) else {
            return;
        };
        if !call.phase.active() || signal.is_some_and(|signal| signal.call_id != call.call_id) {
            return;
        }
        if now() >= call.deadline {
            call.phase = CallPhase::Expired;
            return;
        }
        let outcome = signal
            .map(|signal| signal.outcome)
            .unwrap_or(if legacy_accepted {
                CallOutcome::Accepted
            } else {
                CallOutcome::Declined
            });
        call.phase = match outcome {
            CallOutcome::Ringing => CallPhase::Ringing,
            CallOutcome::Accepted => CallPhase::Accepted,
            CallOutcome::Declined => CallPhase::Declined,
            CallOutcome::Busy => CallPhase::Busy,
            CallOutcome::Expired => CallPhase::Expired,
            CallOutcome::Cancelled => CallPhase::Cancelled,
            CallOutcome::Unknown => return,
        };
    }
    pub fn failed(&mut self, target: &CallTarget, call_id: &str) {
        if let Some(call) = self
            .entries
            .get_mut(target)
            .filter(|call| call.call_id == call_id && call.phase.active())
        {
            call.phase = CallPhase::Unreachable;
        }
    }
    pub fn cancel(&mut self, target: &CallTarget) -> Option<CallSignal> {
        let call = self.entries.get_mut(target)?;
        if !call.phase.active() {
            return None;
        }
        call.phase = CallPhase::Cancelled;
        (call.structured_peer == Some(true)).then(|| CallSignal {
            call_id: call.call_id.clone(),
            outcome: CallOutcome::Cancelled,
        })
    }
    pub fn expire(&mut self, now: Instant) -> Vec<(CallTarget, CallSignal)> {
        let mut signals = Vec::new();
        for (target, call) in &mut self.entries {
            if call.phase.active() && now >= call.deadline {
                call.phase = CallPhase::Expired;
                if call.structured_peer == Some(true) {
                    signals.push((
                        target.clone(),
                        CallSignal {
                            call_id: call.call_id.clone(),
                            outcome: CallOutcome::Expired,
                        },
                    ));
                }
            }
        }
        signals
    }
    pub fn active(&self, target: &CallTarget) -> bool {
        self.entries
            .get(target)
            .is_some_and(|call| call.phase.active())
    }
}

/// Remember a short bounded set per peer so cancellation arriving before its
/// request cannot ring later. This is transient state, never a profile file.
#[derive(Default)]
pub struct CancelledIncomingCalls {
    entries: BTreeMap<CallTarget, VecDeque<(String, Instant)>>,
}
impl CancelledIncomingCalls {
    pub fn remember(&mut self, target: CallTarget, call_id: String, now: Instant) {
        self.prune(now);
        let entries = self.entries.entry(target).or_default();
        if !entries.iter().any(|(id, _)| id == &call_id) {
            entries.push_back((call_id, now));
        }
        while entries.len() > 16 {
            entries.pop_front();
        }
    }
    pub fn contains(&mut self, target: &CallTarget, call_id: &str, now: Instant) -> bool {
        self.prune(now);
        self.entries
            .get(target)
            .is_some_and(|entries| entries.iter().any(|(id, _)| id == call_id))
    }
    fn prune(&mut self, now: Instant) {
        for entries in self.entries.values_mut() {
            entries
                .retain(|(_, time)| now.saturating_duration_since(*time) < Duration::from_secs(60));
        }
        self.entries.retain(|_, entries| !entries.is_empty());
    }
}
#[cfg(test)]
mod tests;
