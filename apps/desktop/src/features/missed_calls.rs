use crate::call_states::CallTarget;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const MAX_MISSED_CALLS: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedReason {
    Expired,
    CallerEnded,
    Disconnected,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MissedCall {
    target: CallTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call_id: Option<String>,
    name: String,
    timestamp: u64,
    reason: MissedReason,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MissedCalls(VecDeque<MissedCall>);

impl MissedCalls {
    pub fn truncate(&mut self) {
        self.0.truncate(MAX_MISSED_CALLS);
    }

    #[cfg(test)]
    pub fn contains(&self, target: &CallTarget, call_id: &str) -> bool {
        self.0
            .iter()
            .any(|call| &call.target == target && call.call_id.as_deref() == Some(call_id))
    }

    #[cfg(test)]
    pub fn record(
        &mut self,
        target: &CallTarget,
        call_id: Option<&str>,
        name: &str,
        timestamp: u64,
        reason: MissedReason,
    ) -> bool {
        if call_id.is_some_and(|call_id| self.contains(target, call_id)) {
            return false;
        }
        self.0.push_front(MissedCall {
            target: target.clone(),
            call_id: call_id.map(ToOwned::to_owned),
            name: name
                .trim()
                .chars()
                .filter(|character| !character.is_control())
                .take(40)
                .collect(),
            timestamp,
            reason,
        });
        self.truncate();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistence_deduplicates_an_invitation_by_the_authenticated_target() {
        let first = CallTarget::Contact("first".into());
        let second = CallTarget::Contact("second".into());
        let mut calls = MissedCalls::default();
        assert!(calls.record(&first, Some("same-id"), "Тёзка", 1, MissedReason::Expired));
        assert!(!calls.record(
            &first,
            Some("same-id"),
            "Тёзка",
            2,
            MissedReason::CallerEnded
        ));
        assert!(calls.record(
            &second,
            Some("same-id"),
            "Тёзка",
            3,
            MissedReason::Disconnected
        ));
        let json = serde_json::to_vec(&calls).unwrap();
        let restored: MissedCalls = serde_json::from_slice(&json).unwrap();
        assert_eq!(restored.0, calls.0);
        assert_eq!(restored.0.len(), 2);
        assert_eq!(restored.0[0].target, second);
        assert!(restored.contains(&first, "same-id"));
    }

    #[test]
    fn keeps_only_the_latest_fifty_calls_including_legacy_calls() {
        let target = CallTarget::RoomPeer("peer".into());
        let mut calls = MissedCalls::default();
        for timestamp in 0..70 {
            assert!(calls.record(&target, None, "Друг", timestamp, MissedReason::Expired));
        }
        assert_eq!(calls.0.len(), MAX_MISSED_CALLS);
        assert_eq!(calls.0.front().unwrap().timestamp, 69);
        assert_eq!(calls.0.back().unwrap().timestamp, 20);
    }
}
