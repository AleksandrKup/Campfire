use super::ALPN;
use super::protocol::{RoomMessage, read_wire, write_wire};
use super::{InternalRoomEvent, Member};
use anyhow::{Context, Result, bail, ensure};
use iroh::{Endpoint, EndpointAddr, endpoint::Connection};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::mpsc;
#[derive(Clone)]
pub(super) struct Handshake {
    pub(super) member: Member,
}
pub(super) fn broadcast_roster(
    peers: &BTreeMap<String, (Member, Connection, mpsc::Sender<RoomMessage>)>,
    members: &[Member],
) {
    for (_, _, sender) in peers.values() {
        let _ = sender.try_send(RoomMessage::Roster(members.to_vec()));
    }
}
pub(super) fn connect_to_member(
    endpoint: Endpoint,
    address: EndpointAddr,
    hello: Handshake,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Arc<super::admission::Admission>,
) {
    tokio::spawn(async move {
        let id = address.id.to_string();
        let lifetime = Duration::from_secs(140);
        let result = tokio::time::timeout(lifetime, async {
            let connection = endpoint.connect(address, ALPN).await?;
            establish_connection(connection, true, hello, internal.clone(), admission).await
        })
        .await;
        let error = match result {
            Ok(Ok(())) => return,
            Ok(Err(error)) => format!(
                "Подключение: {}",
                crate::networking::errors::message(&error)
            ),
            Err(_) => crate::networking::errors::ConnectionFailure::TimedOut
                .message()
                .into(),
        };
        let _ = internal.send(InternalRoomEvent::Failed(id, error)).await;
    });
}
pub(super) async fn establish_connection(
    connection: Connection,
    outgoing: bool,
    hello: Handshake,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Arc<super::admission::Admission>,
) -> Result<()> {
    let result =
        establish_handshake(connection.clone(), outgoing, hello, internal, admission).await;
    if result.is_err() {
        connection.close(1u32.into(), b"room admission rejected");
    }
    result
}

async fn establish_handshake(
    connection: Connection,
    outgoing: bool,
    hello: Handshake,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Arc<super::admission::Admission>,
) -> Result<()> {
    let (mut send_stream, mut receive_stream) = if outgoing {
        connection.open_bi().await?
    } else {
        connection.accept_bi().await?
    };
    let own = &hello.member;
    let secure_hello = |grant| RoomMessage::SecureHello {
        access_decisions: admission
            .access
            .for_members(&[own.address.id, connection.remote_id()]),
        invitation: Box::new(admission.invitation()),
        member: own.clone(),
        permit: admission.own_permit(),
        grant,
    };
    if outgoing {
        write_wire(&mut send_stream, &secure_hello(None)).await?;
    }
    let remote = read_wire(&mut receive_stream).await?;
    let (invitation, mut member, permit, grant, access_decisions) = match remote {
        RoomMessage::AccessRevoked(decision) => {
            if admission.access.apply(decision.clone())? {
                let _ = internal
                    .send(InternalRoomEvent::AccessChanged(decision))
                    .await;
            }
            if admission.access.is_revoked(own.address.id) {
                let _ = internal.send(InternalRoomEvent::OwnAccessRevoked).await;
                bail!(super::access::RevokedAccess);
            }
            bail!("Узел использует устаревшее решение доступа");
        }
        RoomMessage::AdmissionRejected { expired_invitation } => {
            let _ = internal
                .send(InternalRoomEvent::AdmissionRejected(
                    connection.remote_id().to_string(),
                ))
                .await;
            if expired_invitation {
                bail!(super::invitations::ExpiredInvitation);
            }
            bail!("Вход не подтверждён. Для нового запроса выйдите и подключитесь к комнате снова");
        }
        RoomMessage::SecureHello {
            invitation,
            member,
            permit,
            grant,
            access_decisions,
        } => (invitation, member, permit, grant, access_decisions),
        _ => bail!("Версия допуска в комнату не совпала"),
    };
    ensure!(
        member.address.id == connection.remote_id(),
        "Идентичность не совпала"
    );
    ensure!(
        access_decisions.len() <= 2,
        "Слишком много решений доступа в приветствии"
    );
    for decision in &access_decisions {
        ensure!(
            decision.member == own.address.id || decision.member == member.address.id,
            "Решение доступа не относится к этому соединению"
        );
    }
    for decision in admission.access.apply_many(access_decisions)? {
        let _ = internal
            .send(InternalRoomEvent::AccessChanged(decision))
            .await;
    }
    if admission.access.is_revoked(own.address.id) {
        let _ = internal.send(InternalRoomEvent::OwnAccessRevoked).await;
        bail!(super::access::RevokedAccess);
    }
    member.name = member.name.chars().take(40).collect();
    let granted = {
        let decision = tokio::select! {
            decision = admission.authorize(&member, permit.as_ref(), &invitation, &internal) => decision,
            _ = connection.closed() => bail!("Соединение закрыто до подтверждения входа"),
        };
        let granted = match decision {
            Ok(granted) => granted,
            Err(error) => {
                if !outgoing {
                    let _ = write_wire(
                        &mut send_stream,
                        &if error.is::<super::access::RevokedAccess>() {
                            RoomMessage::AccessRevoked(
                                admission
                                    .access
                                    .decision(member.address.id)
                                    .context("Нет подтверждения отзыва")?,
                            )
                        } else {
                            RoomMessage::AdmissionRejected {
                                expired_invitation: error
                                    .is::<super::invitations::ExpiredInvitation>(),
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
        if let Some(grant) = grant {
            admission.remember_permit(grant)?;
        }
        granted
    };
    if member.address.id == invitation.host.id
        && admission
            .remember_invitation((*invitation).clone())
            .is_ok_and(|changed| changed)
    {
        let _ = internal
            .send(InternalRoomEvent::InvitationUpdated(*invitation))
            .await;
    }
    if !outgoing {
        write_wire(&mut send_stream, &secure_hello(granted)).await?;
    }
    let id = connection.remote_id().to_string();
    let (sender, mut receiver) = mpsc::channel(128);
    let (accepted, admission) = tokio::sync::oneshot::channel();
    internal
        .send(InternalRoomEvent::Connected {
            member,
            connection: connection.clone(),
            sender,
            accepted,
        })
        .await?;
    if admission.await.is_err() {
        return Ok(());
    }
    tokio::spawn(async move {
        let reader = async {
            loop {
                let message = read_wire(&mut receive_stream).await?;
                internal
                    .send(InternalRoomEvent::Received(
                        id.clone(),
                        connection.stable_id(),
                        message,
                    ))
                    .await?;
            }
            #[allow(unreachable_code)]
            Ok::<(), anyhow::Error>(())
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
        let _ = internal
            .send(InternalRoomEvent::Disconnected(
                id,
                connection.stable_id(),
                access_decision,
            ))
            .await;
        connection.close(0u32.into(), b"link ended");
    });
    Ok(())
}
