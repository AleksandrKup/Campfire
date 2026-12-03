use super::ALPN;
use super::protocol::{RoomMessage, read_wire, write_wire};
use super::{InternalRoomEvent, Member};
use anyhow::{Context, Result, bail, ensure};
use campfire_application::room::admission::AdmissionFailure;
use campfire_application::room::notice::{ConnectionCause, ConnectionFailure, Notice, Operation};
use iroh::{Endpoint, EndpointAddr, endpoint::Connection};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::mpsc;

const FIRST_ROOM_FRAME_TIMEOUT: Duration = Duration::from_secs(8);
pub(crate) mod pending;
pub(crate) mod transport;
#[cfg(feature = "test-support")]
use crate::reconnect_fixture;
#[cfg(feature = "test-support")]
use pending::SetupPhase;
pub(super) use pending::{AttemptId, PendingConnections};
#[derive(Clone)]
pub(super) struct Handshake {
    pub(super) member: Member,
}

pub(super) fn discovery_roster<'a>(members: impl IntoIterator<Item = &'a Member>) -> Vec<Member> {
    members
        .into_iter()
        .map(|member| Member {
            address: member.address.clone(),
            name: member.name.clone(),
            structured_calls: member.structured_calls,
            presence: Default::default(),
            contact: None,
        })
        .collect()
}

pub(super) fn broadcast_roster(
    peers: &BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>,
    members: &[Member],
) {
    // Discovery only uses endpoint addresses. Live reports already travel
    // directly from their authors and can outgrow the roster frame in a mesh.
    let routes = discovery_roster(members);
    for (_, _, sender) in peers.values() {
        let _ = sender.try_send(RoomMessage::Roster(routes.clone()));
    }
}
fn connect_to_member(
    endpoint: Endpoint,
    address: EndpointAddr,
    hello: Handshake,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Arc<super::admission::Admission>,
    attempt: AttemptId,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let id = address.id.to_string();
        let lifetime = Duration::from_secs(140);
        #[cfg(feature = "test-support")]
        let reconnect = reconnect_fixture::Dial::start(endpoint.id(), &address);
        let result = tokio::time::timeout(lifetime, async {
            #[cfg(feature = "test-support")]
            let observation = super::fixture_activity::handshakes::Attempt::start(true);
            let transport = transport::connect(&endpoint, address).await;
            #[cfg(feature = "test-support")]
            if let Some(trace) = &reconnect {
                match &transport {
                    Ok(connection) => trace.transport_connected(connection),
                    Err(error) => trace
                        .transport_failed(super::fixture_activity::handshakes::outgoing(error).0),
                }
            }
            #[cfg(feature = "test-support")]
            if let Some(observation) = observation {
                observation.finish(
                    transport
                        .as_ref()
                        .err()
                        .map(super::fixture_activity::handshakes::outgoing),
                );
            }
            let connection = transport?;
            establish_attempt(
                connection,
                true,
                hello,
                internal.clone(),
                admission,
                Some(attempt.clone()),
            )
            .await
        })
        .await;
        #[cfg(feature = "test-support")]
        if let Some(trace) = reconnect {
            let outcome = match &result {
                Ok(Ok(())) => "completed",
                Ok(Err(_)) => "failed",
                Err(_) => "timed_out",
            };
            trace.finish(format!("{:?}", attempt.phase()), outcome);
        }
        let cause = match result {
            Ok(Ok(())) => return,
            Ok(Err(error)) => crate::errors::cause(&error),
            Err(_) => ConnectionCause::Transport(ConnectionFailure::TimedOut),
        };
        let _ = internal
            .send(InternalRoomEvent::DialFailed {
                id,
                attempt,
                notice: Notice::Connection(Operation::Dial, cause),
            })
            .await;
    })
}
pub(super) async fn establish_connection(
    connection: Connection,
    outgoing: bool,
    hello: Handshake,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Arc<super::admission::Admission>,
) -> Result<()> {
    establish_attempt(connection, outgoing, hello, internal, admission, None).await
}

struct UnacceptedConnection(Option<Connection>);
impl Drop for UnacceptedConnection {
    fn drop(&mut self) {
        if let Some(connection) = &self.0 {
            connection.close(0u32.into(), b"room setup cancelled");
        }
    }
}

async fn establish_attempt(
    connection: Connection,
    outgoing: bool,
    hello: Handshake,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Arc<super::admission::Admission>,
    attempt: Option<AttemptId>,
) -> Result<()> {
    let mut pending = UnacceptedConnection(Some(connection.clone()));
    let result = establish_handshake(
        connection.clone(),
        outgoing,
        hello,
        internal,
        admission,
        attempt,
    )
    .await;
    if result.is_err() {
        connection.close(1u32.into(), b"room admission rejected");
        pending.0.take();
    } else if matches!(result, Ok(true)) {
        pending.0.take();
    }
    result.map(|_| ())
}

async fn establish_handshake(
    connection: Connection,
    outgoing: bool,
    hello: Handshake,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Arc<super::admission::Admission>,
    attempt: Option<AttemptId>,
) -> Result<bool> {
    #[cfg(feature = "test-support")]
    let progress_attempt = attempt.clone();
    #[cfg(feature = "test-support")]
    let progress = |phase| {
        if let Some(attempt) = &progress_attempt {
            attempt.enter(phase);
        }
    };
    #[cfg(feature = "test-support")]
    progress(SetupPhase::ControlStream);
    let first_frame_deadline = tokio::time::Instant::now() + FIRST_ROOM_FRAME_TIMEOUT;
    let (mut send_stream, mut receive_stream) = if outgoing {
        connection.open_bi().await?
    } else {
        tokio::time::timeout_at(first_frame_deadline, connection.accept_bi()).await??
    };
    let own = &hello.member;
    let secure_hello = |grant: Option<super::admission::Permit>,
                        remote_permit: Option<&super::admission::Permit>| {
        let permit = admission.own_permit();
        let members = policy_members(
            own.address.id,
            connection.remote_id(),
            permit.as_ref(),
            remote_permit,
        );
        RoomMessage::SecureHello {
            admission_delegations: admission.delegations.for_members(&members),
            access_decisions: admission.access.for_members(&members),
            invitation: Box::new(admission.invitation()),
            member: Box::new(own.clone()),
            permit,
            grant: grant.map(Box::new),
        }
    };
    if outgoing {
        #[cfg(feature = "test-support")]
        progress(SetupPhase::SendHello);
        write_wire(&mut send_stream, &secure_hello(None, None)).await?;
    }
    #[cfg(feature = "test-support")]
    progress(SetupPhase::ReceiveHello);
    let remote = if outgoing {
        read_wire(&mut receive_stream).await?
    } else {
        tokio::time::timeout_at(first_frame_deadline, read_wire(&mut receive_stream)).await??
    };
    let (invitation, mut member, permit, grant, access_decisions, admission_delegations) =
        match remote {
            RoomMessage::AdmissionAuthorityRejected(decision) => {
                let changed = admission.delegations.apply_many(vec![decision])?;
                if !changed.is_empty() {
                    let _ = internal
                        .send(InternalRoomEvent::DelegationsChanged(changed))
                        .await;
                }
                bail!(AdmissionFailure::AuthorityRevoked);
            }
            RoomMessage::AccessRevoked(decision) => {
                if admission.access.apply(decision.clone())? {
                    let _ = internal
                        .send(InternalRoomEvent::AccessChanged(decision))
                        .await;
                }
                if admission.access.is_revoked(own.address.id) {
                    let _ = internal.send(InternalRoomEvent::OwnAccessRevoked).await;
                    bail!(AdmissionFailure::AccessRevoked);
                }
                bail!(AdmissionFailure::StaleAccessDecision);
            }
            RoomMessage::AdmissionRejected {
                expired_invitation,
                retryable,
            } => {
                if expired_invitation {
                    bail!(AdmissionFailure::InvitationExpired);
                }
                if retryable {
                    bail!(AdmissionFailure::AwaitingApproval);
                }
                bail!(AdmissionFailure::Rejected);
            }
            RoomMessage::SecureHello {
                invitation,
                member,
                permit,
                grant,
                access_decisions,
                admission_delegations,
            } => (
                invitation,
                *member,
                permit,
                grant.map(|permit| *permit),
                access_decisions,
                admission_delegations,
            ),
            _ => bail!(AdmissionFailure::ProtocolMismatch),
        };
    ensure!(
        member.address.id == connection.remote_id(),
        AdmissionFailure::IdentityMismatch
    );
    if let Some(grant) = &grant {
        ensure!(
            grant.delegated_by().unwrap_or(invitation.host.id) == member.address.id,
            AdmissionFailure::PermitInvalid
        );
    }
    let members = policy_members(
        own.address.id,
        member.address.id,
        admission.own_permit().as_ref(),
        permit.as_ref(),
    );
    ensure!(
        access_decisions.len() <= 4 && admission_delegations.len() <= 4,
        AdmissionFailure::InvalidPolicy
    );
    for decision in &access_decisions {
        ensure!(
            members.contains(&decision.member),
            AdmissionFailure::InvalidPolicy
        );
    }
    for decision in &admission_delegations {
        ensure!(
            members.contains(&decision.member),
            AdmissionFailure::InvalidPolicy
        );
    }
    let mut delegations = admission_delegations;
    for proof in [permit.as_ref(), grant.as_ref()].into_iter().flatten() {
        if let Some(certificate) = &proof.delegation {
            delegations.push(certificate.as_ref().clone());
        }
    }
    let changed = admission.delegations.apply_many(delegations)?;
    if !changed.is_empty() {
        let _ = internal
            .send(InternalRoomEvent::DelegationsChanged(changed))
            .await;
    }
    for decision in admission.access.apply_many(access_decisions)? {
        let _ = internal
            .send(InternalRoomEvent::AccessChanged(decision))
            .await;
    }
    if admission.access.is_revoked(own.address.id) {
        let _ = internal.send(InternalRoomEvent::OwnAccessRevoked).await;
        bail!(AdmissionFailure::AccessRevoked);
    }
    member.name = member.name.chars().take(40).collect();
    let granted = {
        #[cfg(feature = "test-support")]
        progress(SetupPhase::Admission);
        let decision = tokio::select! {
            decision = admission.authorize(&member, permit.as_ref(), &invitation, &internal) => decision,
            _ = connection.closed() => bail!(AdmissionFailure::ClosedBeforeApproval),
        };
        let granted = match decision {
            Ok(granted) => granted,
            Err(error) => {
                if !outgoing {
                    let retryable = retryable_admission_failure(&error);
                    let _ = write_wire(
                        &mut send_stream,
                        &if error.downcast_ref::<AdmissionFailure>()
                            == Some(&AdmissionFailure::AccessRevoked)
                        {
                            RoomMessage::AccessRevoked(
                                admission
                                    .access
                                    .decision(member.address.id)
                                    .context(AdmissionFailure::InvalidPolicy)?,
                            )
                        } else if !retryable
                            && let Some(certificate) = permit
                                .as_ref()
                                .and_then(|permit| permit.delegation.as_ref())
                            && let Some(current) =
                                admission.delegations.decision(certificate.member)
                        {
                            RoomMessage::AdmissionAuthorityRejected(current)
                        } else {
                            RoomMessage::AdmissionRejected {
                                expired_invitation: error.downcast_ref::<AdmissionFailure>()
                                    == Some(&AdmissionFailure::InvitationExpired),
                                retryable,
                            }
                        },
                    )
                    .await;
                    let _ = send_stream.finish();
                    let _ =
                        tokio::time::timeout(Duration::from_secs(2), send_stream.stopped()).await;
                }
                return Err(error);
            }
        };
        if !outgoing
            && invitation.validity.automatic_admission
            && own.address.id != invitation.host.id
        {
            // The incoming peer may have a newer owner-signed invitation.
            // Use it in our response so it can also verify this side.
            let _ = admission.remember_invitation((*invitation).clone());
        }
        if let Some(grant) = grant {
            admission.remember_permit(grant)?;
            let _ = internal.send(InternalRoomEvent::AdmissionRenewed).await;
        }
        granted
    };
    let automatic_admission_deadline = invitation
        .validity
        .automatic_admission
        .then_some(invitation.validity.expires_at);
    if member.address.id == invitation.host.id
        && admission
            .remember_invitation((*invitation).clone())
            .is_ok_and(|changed| changed)
    {
        let _ = internal
            .send(InternalRoomEvent::InvitationUpdated(*invitation))
            .await;
    }
    let existing = permit
        .as_ref()
        .filter(|permit| admission.verify_permit(permit, member.address.id).is_ok());
    let authorization = granted
        .as_ref()
        .filter(|permit| permit.delegation.is_none())
        .or(existing)
        .or(granted.as_ref())
        .cloned();
    if !outgoing {
        write_wire(&mut send_stream, &secure_hello(granted, permit.as_ref())).await?;
    }
    let id = connection.remote_id().to_string();
    let (sender, mut receiver) = mpsc::channel(128);
    let (accepted, admission) = tokio::sync::oneshot::channel();
    #[cfg(feature = "test-support")]
    progress(SetupPhase::ActorQueue);
    internal
        .send(InternalRoomEvent::Connected {
            attempt,
            authorization,
            automatic_admission_deadline,
            member,
            connection: connection.clone(),
            sender,
            accepted,
        })
        .await?;
    #[cfg(feature = "test-support")]
    progress(SetupPhase::ActorAcceptance);
    if admission.await.is_err() {
        return Ok(false);
    }
    tokio::spawn(async move {
        let reader = async {
            while let Ok(message) = read_wire(&mut receive_stream).await {
                if internal
                    .send(InternalRoomEvent::Received(
                        id.clone(),
                        connection.stable_id(),
                        message,
                    ))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        };
        let writer = async {
            while let Some(message) = receiver.recv().await {
                write_wire(&mut send_stream, &message).await?;
            }
            Ok::<(), anyhow::Error>(())
        };
        tokio::select! {
            _ = reader => {}
            _ = writer => {}
            _ = connection.closed() => {}
        }
        let access_decision = super::access::decision_from_close(&connection);
        let delegation = super::delegations::decision_from_close(&connection);
        let _ = internal
            .send(InternalRoomEvent::Disconnected(
                id,
                connection.stable_id(),
                access_decision,
                delegation,
            ))
            .await;
        connection.close(0u32.into(), b"link ended");
    });
    Ok(true)
}

fn policy_members(
    own: iroh::PublicKey,
    remote: iroh::PublicKey,
    own_permit: Option<&super::admission::Permit>,
    remote_permit: Option<&super::admission::Permit>,
) -> Vec<iroh::PublicKey> {
    let mut members = std::collections::BTreeSet::from([own, remote]);
    for permit in [own_permit, remote_permit].into_iter().flatten() {
        if let Some(issuer) = permit.delegated_by() {
            members.insert(issuer);
        }
    }
    members.into_iter().collect()
}

fn retryable_admission_failure(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<AdmissionFailure>(),
        Some(
            AdmissionFailure::AwaitingApproval
                | AdmissionFailure::PermitExpired
                | AdmissionFailure::AuthorityUnavailable
                | AdmissionFailure::AuthorityChanged
                | AdmissionFailure::AuthorityExpired
                | AdmissionFailure::InvitationFromFuture
                | AdmissionFailure::InvitationSuperseded
                | AdmissionFailure::ClosedBeforeApproval
                | AdmissionFailure::LocalPolicyUnreadable
        )
    ) || error.downcast_ref::<std::io::Error>().is_some()
}
