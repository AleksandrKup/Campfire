use super::ALPN;
use super::protocol::{RoomMessage, read_wire, write_wire};
use super::{InternalRoomEvent, Member};
use anyhow::{Context, Result, bail, ensure};
use campfire_application::room::admission::AdmissionFailure;
use campfire_application::room::notice::{ConnectionCause, ConnectionFailure, Notice, Operation};
use iroh::{Endpoint, EndpointAddr, TransportAddr, endpoint::Connection};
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

pub(super) struct Candidate {
    pub(super) attempt: Option<AttemptId>,
    pub(super) authorization: Option<super::admission::Permit>,
    pub(super) automatic_admission_deadline: Option<u64>,
    pub(super) member: Member,
    pub(super) connection: Connection,
}

pub(super) enum LinkStep {
    Bootstrap(tokio::sync::oneshot::Sender<(Box<Candidate>, Vec<Member>)>),
    Confirmed {
        sender: mpsc::Sender<RoomMessage>,
        accepted: tokio::sync::oneshot::Sender<Option<crate::history::HistoryService>>,
    },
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

const MAX_ROSTER_ADDRESS_HINTS: usize = 8;

fn observed_member(member: &Member, connection: Option<&Connection>) -> Member {
    let mut route = EndpointAddr::new(member.address.id);
    if let Some(socket) = connection
        .filter(|connection| connection.remote_id() == member.address.id)
        .and_then(crate::shared_endpoint::selected_direct_path)
        .filter(|socket| usable_socket(*socket))
    {
        route.addrs.insert(TransportAddr::Ip(socket));
    }
    for hint in &member.address.addrs {
        if route.addrs.len() == MAX_ROSTER_ADDRESS_HINTS {
            break;
        }
        if let TransportAddr::Ip(socket) = hint
            && usable_socket(*socket)
        {
            route.addrs.insert(hint.clone());
        }
    }
    Member {
        address: route,
        name: member.name.clone(),
        structured_calls: member.structured_calls,
        presence: Default::default(),
        contact: None,
    }
}

fn usable_socket(socket: std::net::SocketAddr) -> bool {
    socket.port() != 0 && !socket.ip().is_unspecified() && !socket.ip().is_multicast()
}

pub(super) fn connected_roster(
    own: &Member,
    peers: &BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>,
) -> Vec<Member> {
    std::iter::once(observed_member(own, None))
        .chain(
            peers
                .values()
                .map(|(member, connection, _)| observed_member(member, Some(connection))),
        )
        .collect()
}

pub(super) fn broadcast_roster(
    peers: &BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>,
    own: &Member,
    last_sent: &mut Option<Vec<EndpointAddr>>,
) {
    // Discovery only uses endpoint addresses. Live reports already travel
    // directly from their authors and can outgrow the roster frame in a mesh.
    let routes = connected_roster(own, peers);
    let addresses: Vec<_> = routes.iter().map(|member| member.address.clone()).collect();
    if last_sent.as_ref() == Some(&addresses) {
        return;
    }
    let mut delivered = true;
    for (_, _, sender) in peers.values() {
        delivered &= sender.try_send(RoomMessage::Roster(routes.clone())).is_ok();
    }
    if delivered {
        *last_sent = Some(addresses);
    }
}

// When two groups meet, the creator may not have approved every guest in
// the other group yet. Pass the creator's direct route in the other direction
// as well, so those guests can start their own authenticated handshake.
pub(super) fn exchange_creator_routes(
    peers: &BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>,
    creator_id: &str,
) -> bool {
    let Some((creator, connection, sender)) = peers.get(creator_id) else {
        return false;
    };
    if peers.len() < 2 {
        return false;
    }
    let creator = observed_member(creator, Some(connection));
    let mut guests = Vec::with_capacity(peers.len() - 1);
    let mut retry = false;
    for (id, (member, connection, guest_sender)) in peers {
        if id != creator_id {
            guests.push(observed_member(member, Some(connection)));
            retry |= matches!(
                guest_sender.try_send(RoomMessage::Roster(vec![creator.clone()])),
                Err(mpsc::error::TrySendError::Full(_))
            );
        }
    }
    retry |= matches!(
        sender.try_send(RoomMessage::Roster(guests)),
        Err(mpsc::error::TrySendError::Full(_))
    );
    retry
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
        let grant = admission.grant_for_returning_peer(connection.remote_id());
        write_wire(&mut send_stream, &secure_hello(grant, None)).await?;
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
        if let Some(grant) = grant
            && admission.remember_permit(grant)?
        {
            let _ = internal.send(InternalRoomEvent::AdmissionRenewed).await;
        }
        granted
    };
    let automatic_admission_deadline = invitation
        .validity
        .automatic_admission
        .then_some(invitation.validity.expires_at);
    let updated = if member.address.id == invitation.host.id {
        admission.remember_invitation(*invitation)
    } else if own.address.id != invitation.host.id && invitation.validity.automatic_admission {
        // A guest may carry a newer signed validity window. Only the creator
        // can replace the stored creator address and participant hints.
        admission.remember_signed_validity(&invitation)
    } else {
        Ok(false)
    };
    if updated.is_ok_and(|changed| changed) {
        let _ = internal.send(InternalRoomEvent::InvitationUpdated).await;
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
    let (reply, proposal) = tokio::sync::oneshot::channel();
    #[cfg(feature = "test-support")]
    progress(SetupPhase::ActorQueue);
    internal
        .send(InternalRoomEvent::Candidate {
            link: Box::new(Candidate {
                attempt,
                authorization,
                automatic_admission_deadline,
                member,
                connection: connection.clone(),
            }),
            step: LinkStep::Bootstrap(reply),
        })
        .await?;
    let Ok((link, bootstrap)) = proposal.await else {
        return Ok(false);
    };
    // Both sides already send a roster first, including 0.2.21. Exchange
    // those frames in the setup task. A hello alone does not mean the other
    // side accepted our grant or chose this connection over a duplicate.
    #[cfg(feature = "test-support")]
    progress(SetupPhase::ConfirmRoster);
    let roster = tokio::time::timeout(FIRST_ROOM_FRAME_TIMEOUT, async {
        write_wire(&mut send_stream, &RoomMessage::Roster(bootstrap)).await?;
        let frame = read_wire(&mut receive_stream).await?;
        ensure!(
            matches!(&frame, RoomMessage::Roster(_)),
            AdmissionFailure::ProtocolMismatch
        );
        Ok::<_, anyhow::Error>(frame)
    })
    .await??;
    let (sender, mut receiver) = mpsc::channel(128);
    let (accepted, activated) = tokio::sync::oneshot::channel();
    internal
        .send(InternalRoomEvent::Candidate {
            link,
            step: LinkStep::Confirmed { sender, accepted },
        })
        .await?;
    #[cfg(feature = "test-support")]
    progress(SetupPhase::ActorAcceptance);
    let Ok(history) = activated.await else {
        return Ok(false);
    };
    tokio::spawn(async move {
        let reader = async {
            // Deliver the consumed roster in order, through the same active
            // connection and revocation checks as all subsequent updates.
            let mut next = Ok(roster);
            while let Ok(message) = next {
                // Backpressure the sender only on a sustained history failure.
                // Keep the room actor, local confirmations, outgoing control
                // stream and independent media paths free to make progress.
                if matches!(message, RoomMessage::Text(_))
                    && let Some(history) = &history
                {
                    wait_for_chat_capacity(|| history.write_state()).await;
                }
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
                next = read_wire(&mut receive_stream).await;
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

async fn wait_for_chat_capacity(
    mut state: impl FnMut() -> campfire_application::history::HistoryWriteState,
) {
    while state() == campfire_application::history::HistoryWriteState::Full {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
#[tokio::test]
async fn chat_reception_resumes_after_backlog_and_can_be_interrupted() {
    use campfire_application::history::HistoryWriteState;
    let mut states = [HistoryWriteState::Full, HistoryWriteState::Retrying].into_iter();
    tokio::time::timeout(
        Duration::from_secs(2),
        wait_for_chat_capacity(|| states.next().unwrap()),
    )
    .await
    .unwrap();
    assert_eq!(states.len(), 0);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(5),
            wait_for_chat_capacity(|| HistoryWriteState::Full)
        )
        .await
        .is_err()
    );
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
                | AdmissionFailure::InvitationWrongRoom
                | AdmissionFailure::PermitExpired
                | AdmissionFailure::PermitFromFuture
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

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) async fn roster_uses_authenticated_observed_tuple_without_accumulating_hints()
    -> Result<()> {
        let first = super::super::loopback_endpoint_builder()?
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await?;
        let second = super::super::loopback_endpoint_builder()?.bind().await?;
        let result = tokio::time::timeout(Duration::from_secs(8), async {
            let (incoming, outgoing) = tokio::join!(
                async {
                    let accepted = first.accept().await.context("No incoming connection")?;
                    Ok::<_, anyhow::Error>(accepted.await?)
                },
                second.connect(first.addr(), ALPN)
            );
            let incoming = incoming?;
            let _outgoing = outgoing?;
            let observed = incoming
                .paths()
                .into_iter()
                .find(|path| path.is_selected())
                .and_then(|path| match path.remote_addr() {
                    TransportAddr::Ip(socket) => Some(*socket),
                    _ => None,
                })
                .context("No selected direct path")?;
            let mut advertised = EndpointAddr::new(second.id());
            for port in 1..=32 {
                advertised = advertised.with_ip_addr(([127, 0, 0, 1], port).into());
            }
            let member = Member {
                address: advertised.clone(),
                name: "Guest".into(),
                structured_calls: true,
                presence: Default::default(),
                contact: None,
            };
            let listed = observed_member(&member, Some(&incoming));
            ensure!(listed.address.ip_addrs().any(|socket| *socket == observed));
            ensure!(listed.address.addrs.len() == MAX_ROSTER_ADDRESS_HINTS);
            ensure!(member.address == advertised);
            ensure!(listed.presence == Default::default());

            let own = Member {
                address: first.addr(),
                name: "Owner".into(),
                structured_calls: true,
                presence: Default::default(),
                contact: None,
            };
            let (sender, mut receiver) = mpsc::channel(1);
            sender.try_send(RoomMessage::Watch(true))?;
            let peers = BTreeMap::from([(
                member.address.id.to_string(),
                (member.clone(), incoming.clone(), sender.clone()),
            )]);
            let mut last_sent = None;
            broadcast_roster(&peers, &own, &mut last_sent);
            ensure!(
                last_sent.is_none(),
                "A full queue must not acknowledge the roster"
            );
            ensure!(matches!(receiver.try_recv(), Ok(RoomMessage::Watch(true))));
            broadcast_roster(&peers, &own, &mut last_sent);
            ensure!(last_sent.is_some());
            let RoomMessage::Roster(routes) = receiver.try_recv()? else {
                bail!("The roster was not retried after the queue drained");
            };
            ensure!(routes.len() == 2);
            ensure!(
                routes[1]
                    .address
                    .ip_addrs()
                    .any(|socket| *socket == observed)
            );
            broadcast_roster(&peers, &own, &mut last_sent);
            ensure!(matches!(
                receiver.try_recv(),
                Err(mpsc::error::TryRecvError::Empty)
            ));

            let unrelated = Member {
                address: EndpointAddr::new(iroh::SecretKey::generate().public())
                    .with_ip_addr(([127, 0, 0, 1], 123).into()),
                ..member
            };
            let unrelated_listed = observed_member(&unrelated, Some(&incoming));
            ensure!(
                !unrelated_listed
                    .address
                    .ip_addrs()
                    .any(|socket| *socket == observed)
            );
            Ok::<_, anyhow::Error>(())
        })
        .await;
        tokio::join!(first.close(), second.close());
        result??;
        Ok(())
    }
}
