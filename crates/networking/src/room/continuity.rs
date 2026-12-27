//! An authenticated handoff can finish before the old QUIC close reaches
//! every participant. Compare generations only within this visit to this
//! room, never between accounts or based on wall clocks or IP addresses.

use super::Member;
use iroh::PublicKey;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub(super) struct Visit {
    nonce: u64,
    generation: u64,
}

impl Visit {
    pub(super) fn fresh() -> Self {
        Self {
            nonce: rand::random(),
            generation: 0,
        }
    }

    pub(super) fn next(self) -> Self {
        Self {
            generation: self.generation.saturating_add(1),
            ..self
        }
    }

    /// The caller checks the room and authenticated peer key first. This
    /// hint cannot grant membership or replace a different participant.
    pub(super) fn prefers(candidate: Option<Self>, current: Option<Self>) -> Option<bool> {
        let (candidate, current) = (candidate?, current?);
        (candidate.nonce == current.nonce && candidate.generation != current.generation)
            .then_some(candidate.generation > current.generation)
    }
}

/// Travels only inside the confirmed profile transfer. Never populate the
/// recipient set using third-party rosters or addresses from an invitation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomContinuation {
    pub(super) previous: Visit,
    pub(super) participants: BTreeSet<PublicKey>,
}

impl RoomContinuation {
    pub fn capture(members: &[Member], own_id: &str) -> Option<Self> {
        let own = own_id.parse::<PublicKey>().ok()?;
        let previous = members
            .iter()
            .find(|peer| peer.address.id == own)?
            .presence
            .visit?;
        let participants = members
            .iter()
            .map(|member| member.address.id)
            .filter(|id| *id != own)
            .collect();
        Some(Self {
            previous,
            participants,
        })
    }
}
