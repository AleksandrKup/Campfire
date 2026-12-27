use super::super::{InternalRoomEvent, Invite, Member, continuity::Visit};
use super::super::{admission::Admission, connections::Candidate, timestamp};
use super::super::{
    connections::PendingConnections,
    discovery::{DialRoutes, PeerDirectory},
    protocol::RoomMessage,
};
use iroh::{
    Endpoint,
    endpoint::{Connection, Side},
};
use std::collections::{BTreeMap, HashMap, HashSet};
use tokio::sync::mpsc;

pub(super) type ConnectedPeers = BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>;

/// Only one end arbitrates crossed dials. If both ends kept the first hello
/// they saw, they could choose opposite connections. Holding this claim up to
/// confirmation prevents two links for one visit from exchanging both rosters
/// and replacing the route after the first voice frame has already been sent.
#[derive(Default)]
pub(super) struct RosterClaims(HashMap<(iroh::PublicKey, Visit), std::sync::Weak<Side>>);

impl RosterClaims {
    pub(super) fn cancel_outgoing(&mut self) {
        // A cancelled dial may still own its token in a queued Confirmed
        // event. The actor will reject it by AttemptId on receipt.
        self.0
            .retain(|_, pending| pending.upgrade().is_some_and(|side| *side == Side::Server));
    }

    pub(super) fn acquire(
        &mut self,
        own: iroh::PublicKey,
        peer: iroh::PublicKey,
        visit: Option<Visit>,
        active: Option<Visit>,
        setup: Option<&std::sync::Arc<Side>>,
    ) -> bool {
        // Older peers may select a direction before confirming the link.
        // Leave the original tie-break intact for them, even with a visit.
        let (Some(visit), Some(setup)) = (visit.filter(|_| own > peer), setup) else {
            return true;
        };
        if active == Some(visit) {
            return false;
        }
        self.0.retain(|_, pending| pending.strong_count() > 0);
        let std::collections::hash_map::Entry::Vacant(slot) = self.0.entry((peer, visit)) else {
            return false;
        };
        slot.insert(std::sync::Arc::downgrade(setup));
        true
    }
}

pub(super) struct CheckedEntry {
    pub(super) first_automatic_entry: bool,
}

impl Candidate {
    // Recheck on confirmation. Revocation, expiry, a handoff or a competing
    // connection may have occurred while the peer was reading our roster.
    pub(super) fn check_entry(
        &self,
        own: &Member,
        peer_id: &str,
        peers: &ConnectedPeers,
        admission: &Admission,
        creator: iroh::PublicKey,
    ) -> Option<CheckedEntry> {
        let connection = &self.connection;
        if connection.close_reason().is_some() {
            return None;
        }
        let peer = self.member.address.id;
        for key in [peer, own.address.id] {
            if let Some(decision) = admission.access.decision(key)
                && decision.revoked
            {
                let _ = super::super::access::close_revoked(connection, &decision);
                return None;
            }
        }
        if let Some((previous, current, _)) = peers.get(peer_id)
            && current.close_reason().is_none()
            && !prefer_replacement(
                &own.address.id.to_string(),
                peer_id,
                (current.side(), previous.presence.visit),
                (connection.side(), self.member.presence.visit),
            )
        {
            connection.close(0u32.into(), b"duplicate");
            return None;
        }
        if let Some(permit) = &self.authorization
            && admission.verify_permit(permit, peer).is_err()
        {
            super::access::close_invalid_authority(admission, connection, peer, permit);
            return None;
        }
        let first_automatic_entry = self.authorization.is_none()
            && peer != creator
            && admission.delegations.active(peer).is_none()
            && !admission.witnessed_member(&peer);
        if first_automatic_entry
            && self
                .automatic_admission_deadline
                .is_none_or(|deadline| deadline <= timestamp())
        {
            connection.close(0u32.into(), b"organizer lease expired before admission");
            return None;
        }
        Some(CheckedEntry {
            first_automatic_entry,
        })
    }
}

pub(super) fn event_uses_active_connection(
    event: &InternalRoomEvent,
    peers: &ConnectedPeers,
) -> bool {
    match event {
        InternalRoomEvent::Chat(id, connection_id, _, _) => {
            peers.get(id).is_some_and(|(_, connection, _)| {
                connection.stable_id() == *connection_id
                    && super::super::connections::may_finish_chat(connection)
            })
        }
        InternalRoomEvent::Received(id, connection_id, _)
        | InternalRoomEvent::VideoKeyframeRequested(id, connection_id) => {
            peers.get(id).is_some_and(|(_, connection, _)| {
                connection.stable_id() == *connection_id && connection.close_reason().is_none()
            })
        }
        _ => true,
    }
}

pub(super) fn acknowledge_candidate<Accepted>(
    candidate: &Connection,
    current: Option<&Connection>,
    accepted: tokio::sync::oneshot::Sender<Accepted>,
    intake: Accepted,
) -> bool {
    if candidate.close_reason().is_some() || accepted.send(intake).is_err() {
        candidate.close(0u32.into(), b"setup cancelled");
        return false;
    }
    if let Some(current) = current {
        current.close(0u32.into(), b"preferred link available");
    }
    true
}

pub(super) struct DiscoveryConnector<'a> {
    pub(super) endpoint: &'a Endpoint,
    pub(super) own: &'a Member,
    pub(super) internal: &'a mpsc::Sender<InternalRoomEvent>,
    pub(super) admission: &'a std::sync::Arc<super::super::admission::Admission>,
}
impl DiscoveryConnector<'_> {
    pub(super) fn connect_missing(
        &self,
        directory: &mut PeerDirectory,
        peers: &ConnectedPeers,
        connecting: &mut PendingConnections,
        rejected: &HashSet<String>,
        failed_peer: Option<&str>,
    ) {
        let invitation = self.admission.invitation();
        let host = invitation.host.id;
        let host_id = host.to_string();
        let creator = self.endpoint.id() == host;
        let discover_guests = !creator
            && (self.admission.own_permit().is_some() || invitation.validity.automatic_admission);
        let routes = if !discover_guests {
            DialRoutes::ConfirmedWithFreshHints
        } else if peers.contains_key(&host_id) {
            DialRoutes::KnownWithReverseFallback
        } else {
            DialRoutes::Known
        };
        let candidates = directory.pending(
            routes,
            |key| {
                let id = key.to_string();
                id != host_id
                    && failed_peer != Some(id.as_str())
                    && !peers.contains_key(&id)
                    && !connecting.contains(&id)
                    && !rejected.contains(&id)
                    && !self.admission.access.is_revoked(*key)
                    && (discover_guests
                        || (creator && self.admission.has_approved(key))
                        || (!creator && self.admission.witnessed_member(key)))
            },
            8usize.saturating_sub(connecting.len()),
        );
        for address in candidates {
            connecting.connect(
                self.endpoint.clone(),
                address,
                super::super::connections::Handshake {
                    member: self.own.clone(),
                },
                self.internal.clone(),
                self.admission.clone(),
            );
        }
    }
}

pub(super) fn attach_participant_routes(
    invitation: &mut Invite,
    own: &Member,
    peers: &ConnectedPeers,
) {
    invitation.include_participants(
        std::iter::once(own)
            .chain(peers.values().map(|(member, _, _)| member))
            .map(|member| &member.address),
    );
}

pub(super) fn prefer_replacement(
    own_id: &str,
    remote_id: &str,
    (current, previous_visit): (Side, Option<Visit>),
    (candidate, next_visit): (Side, Option<Visit>),
) -> bool {
    if let Some(newer) = Visit::prefers(next_visit, previous_visit) {
        return newer;
    }
    let preferred = if own_id > remote_id {
        Side::Client
    } else {
        Side::Server
    };
    current != preferred && candidate == preferred
}
pub(super) fn coordinates_discovery(own_id: &str, host_id: &str, peers: &ConnectedPeers) -> bool {
    own_id == host_id || !peers.contains_key(host_id)
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    use anyhow::{Context, Result, ensure};
    use std::time::Duration;

    pub(crate) async fn orphaned_common_member_announces_despite_a_lower_connected_key()
    -> Result<()> {
        let mut identities = [iroh::SecretKey::generate(), iroh::SecretKey::generate()];
        identities.sort_by_key(iroh::SecretKey::public);
        let lower = super::super::super::loopback_endpoint_builder()?
            .secret_key(identities[0].clone())
            .bind()
            .await?;
        let common = super::super::super::loopback_endpoint_builder()?
            .secret_key(identities[1].clone())
            .alpns(vec![super::super::super::ALPN.to_vec()])
            .bind()
            .await?;
        let result = tokio::time::timeout(Duration::from_secs(8), async {
            let (incoming, outgoing) = tokio::join!(
                async {
                    let accepted = common.accept().await.context("No incoming connection")?;
                    Ok::<_, anyhow::Error>(accepted.await?)
                },
                lower.connect(common.addr(), super::super::super::ALPN)
            );
            let incoming = incoming?;
            let _outgoing = outgoing?;
            let (sender, _receiver) = mpsc::channel(1);
            let member = Member {
                address: lower.addr(),
                name: "Lower key".into(),
                structured_calls: true,
                presence: Default::default(),
                contact: None,
            };
            let mut peers = ConnectedPeers::new();
            peers.insert(lower.id().to_string(), (member, incoming, sender));
            let absent_host = iroh::SecretKey::generate().public().to_string();
            ensure!(common.id().to_string() > lower.id().to_string());
            ensure!(coordinates_discovery(
                &common.id().to_string(),
                &absent_host,
                &peers
            ));
            ensure!(!coordinates_discovery(
                &common.id().to_string(),
                &lower.id().to_string(),
                &peers
            ));
            Ok::<_, anyhow::Error>(())
        })
        .await;
        tokio::join!(lower.close(), common.close());
        result??;
        Ok(())
    }
}
