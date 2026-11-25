use crate::localization::tr;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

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
    pub fn label(self) -> &'static str {
        match self {
            Self::Preparing => tr!(connecting_2),
            Self::Ringing => tr!(calling),
            Self::Accepted => tr!(accepted),
            Self::Declined => tr!(declined),
            Self::Busy => tr!(busy),
            Self::Expired => tr!(timed_out),
            Self::Cancelled => tr!(invite_canceled),
            Self::Unreachable => tr!(unavailable),
        }
    }
}
pub struct OutgoingCall {
    pub call_id: String,
    pub name: String,
    pub phase: CallPhase,
    pub structured_peer: Option<bool>,
    deadline: Instant,
}
#[derive(Default)]
pub struct OutgoingCalls {
    pub entries: BTreeMap<CallTarget, OutgoingCall>,
}
impl OutgoingCalls {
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
    pub fn answer(
        &mut self,
        target: &CallTarget,
        signal: Option<&CallSignal>,
        legacy_accepted: bool,
    ) {
        let Some(call) = self.entries.get_mut(target) else {
            return;
        };
        if !call.phase.active() || signal.is_some_and(|signal| signal.call_id != call.call_id) {
            return;
        }
        if Instant::now() >= call.deadline {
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
mod tests {
    use super::*;
    #[test]
    fn answer_after_deadline_is_expired_even_before_timer_poll() {
        let target = CallTarget::Contact("friend".into());
        let mut calls = OutgoingCalls::default();
        calls.start(
            target.clone(),
            "Friend".into(),
            "id".into(),
            Instant::now() - Duration::from_secs(31),
            Some(true),
        );
        calls.answer(
            &target,
            Some(&CallSignal {
                call_id: "id".into(),
                outcome: CallOutcome::Accepted,
            }),
            true,
        );
        assert_eq!(calls.entries[&target].phase, CallPhase::Expired);
        assert_eq!(
            calls.delivered(&target, "id", true).unwrap().outcome,
            CallOutcome::Expired
        );
    }
    #[test]
    fn stale_answers_and_late_delivery_cannot_revive_an_old_invitation() {
        let target = CallTarget::Contact("friend".into());
        let start = Instant::now();
        let mut calls = OutgoingCalls::default();
        assert!(calls.start(target.clone(), "Friend".into(), "first".into(), start, None));
        assert!(!calls.start(
            target.clone(),
            "Friend".into(),
            "duplicate".into(),
            start,
            None
        ));
        calls.cancel(&target);
        assert_eq!(
            calls.delivered(&target, "first", true).unwrap().outcome,
            CallOutcome::Cancelled
        );
        assert!(calls.start(
            target.clone(),
            "Friend".into(),
            "second".into(),
            start,
            None
        ));
        calls.answer(
            &target,
            Some(&CallSignal {
                call_id: "first".into(),
                outcome: CallOutcome::Accepted,
            }),
            true,
        );
        assert_eq!(calls.entries[&target].phase, CallPhase::Preparing);
        calls.answer(
            &target,
            Some(&CallSignal {
                call_id: "second".into(),
                outcome: CallOutcome::Busy,
            }),
            false,
        );
        calls.delivered(&target, "second", true);
        assert_eq!(calls.entries[&target].phase, CallPhase::Busy);
        calls.start(
            target.clone(),
            "Friend".into(),
            "third".into(),
            start,
            Some(true),
        );
        assert_eq!(
            calls.expire(start + Duration::from_secs(30))[0].1.outcome,
            CallOutcome::Expired
        );
        calls.answer(
            &target,
            Some(&CallSignal {
                call_id: "third".into(),
                outcome: CallOutcome::Accepted,
            }),
            true,
        );
        assert_eq!(calls.entries[&target].phase, CallPhase::Expired);
    }
    #[test]
    fn cancellation_before_request_is_bounded_and_eventually_expires() {
        let target = CallTarget::RoomPeer("peer".into());
        let start = Instant::now();
        let mut cancelled = CancelledIncomingCalls::default();
        for index in 0..40 {
            cancelled.remember(target.clone(), index.to_string(), start);
        }
        assert!(!cancelled.contains(&target, "0", start));
        assert!(cancelled.contains(&target, "39", start));
        assert!(!cancelled.contains(&target, "39", start + Duration::from_secs(60)));
    }
}
