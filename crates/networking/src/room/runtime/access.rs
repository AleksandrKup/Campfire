use super::super::{Event, protocol::RoomMessage, voice};
use super::ConnectedPeers;
use campfire_application::room::{admission::AdmissionFailure, notice::Notice};
use iroh::endpoint::Connection;
use std::collections::BTreeMap;
use tokio::sync::mpsc;

pub(super) fn queue_access_updates(
    sender: mpsc::Sender<RoomMessage>,
    decisions: Vec<super::super::AccessDecision>,
) {
    tokio::spawn(async move {
        for decision in decisions {
            if sender
                .send(RoomMessage::AccessDecision(decision))
                .await
                .is_err()
            {
                break;
            }
        }
    });
}
pub(super) fn broadcast_access(peers: &ConnectedPeers, decision: &super::super::AccessDecision) {
    for (_, _, sender) in peers.values() {
        queue_access_updates(sender.clone(), vec![decision.clone()]);
    }
}
pub(super) async fn enforce_access(
    admission: &super::super::admission::Admission,
    peers: &ConnectedPeers,
    voice_gates: &mut voice::PeerVoiceGates,
    own: iroh::PublicKey,
    access_recovery: &super::super::access::SelfAccessRecovery,
    events: &mpsc::Sender<Event>,
) -> bool {
    for (id, (member, connection, _)) in peers {
        if let Some(decision) = admission.access.decision(member.address.id)
            && decision.revoked
        {
            voice_gates.remove(id);
            if super::super::access::close_revoked(connection, &decision).is_err() {
                connection.close(0u32.into(), b"access revoked");
            }
        }
    }
    let _ = events
        .send(Event::MemberAccess(admission.access.all()))
        .await;
    if admission.access.is_revoked(own) && !access_recovery.waiting(std::time::Instant::now()) {
        let _ = events.send(Event::AccessRevoked).await;
        true
    } else {
        false
    }
}

pub(super) fn close_invalid_authority(
    admission: &super::super::admission::Admission,
    connection: &Connection,
    member: iroh::PublicKey,
    permit: &super::super::admission::Permit,
) {
    let issuer = permit.delegated_by().unwrap_or(member);
    if let Some(decision) = admission
        .access
        .decision(member)
        .filter(|decision| decision.revoked)
        .or_else(|| {
            admission
                .access
                .decision(issuer)
                .filter(|decision| decision.revoked)
        })
        && super::super::access::close_revoked(connection, &decision).is_ok()
    {
        return;
    }
    if let Some(decision) = admission.delegations.decision(issuer)
        && super::super::delegations::close_revoked(connection, &decision).is_ok()
    {
        return;
    }
    connection.close(0u32.into(), b"admission authority revoked");
}
pub(super) async fn enforce_delegations(
    admission: &super::super::admission::Admission,
    peers: &ConnectedPeers,
    authorizations: &BTreeMap<String, super::super::admission::Permit>,
    voice_gates: &mut voice::PeerVoiceGates,
    events: &mpsc::Sender<Event>,
) {
    let permit_update = admission.refresh_own_permit();
    for (id, (member, connection, _)) in peers {
        if let Some(permit) = authorizations.get(id)
            && admission
                .ensure_active_authority(permit, member.address.id)
                .is_err()
        {
            voice_gates.remove(id);
            close_invalid_authority(admission, connection, member.address.id, permit);
        }
    }
    let _ = events
        .send(Event::AdmissionDelegations(admission.delegations.all()))
        .await;
    if let Err(error) = permit_update {
        let _ = events.send(Event::Status(policy_notice(&error))).await;
    }
}
pub(super) fn policy_notice(error: &anyhow::Error) -> Notice {
    error
        .downcast_ref::<AdmissionFailure>()
        .map_or(Notice::SettingsSaveFailed, |reason| {
            Notice::Admission(*reason)
        })
}
