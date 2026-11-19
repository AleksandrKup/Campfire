use super::ALPN;
use super::protocol::{RoomMessage, read_wire, write_wire};
use super::{InternalRoomEvent, Member};
use anyhow::{Result, bail, ensure};
use iroh::{Endpoint, EndpointAddr, endpoint::Connection};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::mpsc;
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
    hello: RoomMessage,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Option<Arc<super::admission::Admission>>,
) {
    tokio::spawn(async move {
        let id = address.id.to_string();
        let lifetime = if admission.is_some() {
            Duration::from_secs(140)
        } else {
            Duration::from_secs(12)
        };
        let result = tokio::time::timeout(lifetime, async {
            let protocol = if admission.is_some() {
                super::APPROVAL_ALPN
            } else {
                ALPN
            };
            let connection = endpoint.connect(address, protocol).await?;
            establish_connection(connection, true, hello, internal.clone(), admission).await
        })
        .await;
        let error = match result {
            Ok(Ok(())) => return,
            Ok(Err(error)) => format!("Подключение: {error:#}"),
            Err(_) => "Время подключения истекло".into(),
        };
        let _ = internal.send(InternalRoomEvent::Failed(id, error)).await;
    });
}
#[cfg(test)]
pub(super) async fn establish_room_connection(
    connection: Connection,
    outgoing: bool,
    hello: RoomMessage,
    internal: mpsc::Sender<InternalRoomEvent>,
) -> Result<()> {
    establish_connection(connection, outgoing, hello, internal, None).await
}

pub(super) async fn establish_connection(
    connection: Connection,
    outgoing: bool,
    hello: RoomMessage,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Option<Arc<super::admission::Admission>>,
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
    hello: RoomMessage,
    internal: mpsc::Sender<InternalRoomEvent>,
    admission: Option<Arc<super::admission::Admission>>,
) -> Result<()> {
    let (mut send_stream, mut receive_stream) = if outgoing {
        connection.open_bi().await?
    } else {
        connection.accept_bi().await?
    };
    let RoomMessage::Hello {
        secret: expected,
        member: own,
    } = &hello
    else {
        bail!("Некорректное приветствие");
    };
    let secure_hello = |grant| RoomMessage::SecureHello {
        secret: expected.clone(),
        member: own.clone(),
        permit: admission
            .as_ref()
            .and_then(|admission| admission.own_permit()),
        grant,
    };
    if outgoing {
        write_wire(
            &mut send_stream,
            &if admission.is_some() {
                secure_hello(None)
            } else {
                hello.clone()
            },
        )
        .await?;
    }
    let remote = read_wire(&mut receive_stream).await?;
    let (secret, mut member, permit, grant) = match (admission.is_some(), remote) {
        (true, RoomMessage::AdmissionRejected) => {
            let _ = internal
                .send(InternalRoomEvent::AdmissionRejected(
                    connection.remote_id().to_string(),
                ))
                .await;
            bail!("Вход не подтверждён. Для нового запроса выйдите и подключитесь к комнате снова");
        }
        (false, RoomMessage::Hello { secret, member }) => (secret, member, None, None),
        (
            true,
            RoomMessage::SecureHello {
                secret,
                member,
                permit,
                grant,
            },
        ) => (secret, member, permit, grant),
        _ => bail!("Версия допуска в комнату не совпала"),
    };
    ensure!(*expected == secret, "Приглашение не подходит к комнате");
    ensure!(
        member.address.id == connection.remote_id(),
        "Идентичность не совпала"
    );
    member.name = member.name.chars().take(40).collect();
    let granted = if let Some(admission) = &admission {
        let granted = match admission
            .authorize(&member, permit.as_ref(), &internal)
            .await
        {
            Ok(granted) => granted,
            Err(error) => {
                if !outgoing {
                    let _ = write_wire(&mut send_stream, &RoomMessage::AdmissionRejected).await;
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
    } else {
        None
    };
    if !outgoing {
        write_wire(
            &mut send_stream,
            &if admission.is_some() {
                secure_hello(granted)
            } else {
                hello
            },
        )
        .await?;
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
                    .send(InternalRoomEvent::Received(id.clone(), message))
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
        let _ = internal
            .send(InternalRoomEvent::Disconnected(id, connection.stable_id()))
            .await;
        connection.close(0u32.into(), b"link ended");
    });
    Ok(())
}
