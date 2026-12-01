use super::super::{InternalRoomEvent, Invite, Member};
use super::super::{
    connections::PendingConnections,
    discovery::{DialRoutes, PeerDirectory},
    protocol::RoomMessage,
};
use iroh::{
    Endpoint,
    endpoint::{Connection, Side},
};
use std::collections::{BTreeMap, HashSet};
use tokio::sync::mpsc;

pub(super) type ConnectedPeers = BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>;

pub(super) fn event_uses_active_connection(
    event: &InternalRoomEvent,
    peers: &ConnectedPeers,
) -> bool {
    match event {
        InternalRoomEvent::Received(id, connection_id, _)
        | InternalRoomEvent::VideoKeyframeRequested(id, connection_id) => {
            peers.get(id).is_some_and(|(_, connection, _)| {
                connection.stable_id() == *connection_id && connection.close_reason().is_none()
            })
        }
        _ => true,
    }
}

pub(super) fn acknowledge_candidate(
    candidate: &Connection,
    current: Option<&Connection>,
    accepted: tokio::sync::oneshot::Sender<()>,
) -> bool {
    if accepted.send(()).is_err() {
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
        let host = self.admission.invitation().host.id;
        let host_id = host.to_string();
        let creator = self.endpoint.id() == host;
        let routes = match creator {
            true => DialRoutes::ConfirmedWithFreshHints,
            false
                if self.admission.own_permit().is_some()
                    || self.admission.invitation().validity.automatic_admission =>
            {
                if peers.contains_key(&host_id) {
                    DialRoutes::KnownWithReverseFallback
                } else {
                    DialRoutes::Known
                }
            }
            _ => return,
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
                    && (!creator || self.admission.has_approved(key))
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
    current: Side,
    candidate: Side,
) -> bool {
    let preferred = if own_id > remote_id {
        Side::Client
    } else {
        Side::Server
    };
    current != preferred && candidate == preferred
}
pub(super) fn coordinates_discovery(own_id: &str, host_id: &str, peers: &ConnectedPeers) -> bool {
    own_id == host_id
        || (!peers.contains_key(host_id) && peers.keys().all(|peer| own_id < peer.as_str()))
}
