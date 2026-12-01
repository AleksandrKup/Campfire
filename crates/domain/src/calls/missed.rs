//! Bounded history of missed call invitations.

use super::CallTarget;
use crate::profile::MAX_DISPLAY_NAME_CHARS;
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
pub struct MissedCall {
    target: CallTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call_id: Option<String>,
    pub name: String,
    pub timestamp: u64,
    pub reason: MissedReason,
}

impl MissedCall {
    pub fn target(&self) -> &CallTarget {
        &self.target
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MissedCalls(VecDeque<MissedCall>);

impl MissedCalls {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &MissedCall> {
        self.0.iter()
    }

    pub fn truncate(&mut self) {
        self.0.truncate(MAX_MISSED_CALLS);
    }

    pub fn contains(&self, target: &CallTarget, call_id: &str) -> bool {
        self.0
            .iter()
            .any(|call| &call.target == target && call.call_id.as_deref() == Some(call_id))
    }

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
                .take(MAX_DISPLAY_NAME_CHARS)
                .collect(),
            timestamp,
            reason,
        });
        self.truncate();
        true
    }
}
