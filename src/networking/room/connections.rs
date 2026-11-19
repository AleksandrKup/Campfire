use super::ALPN;
use super::protocol::{RoomMessage, read_wire, write_wire};
use super::{InternalRoomEvent, Member};
use anyhow::{Result, bail, ensure};
use iroh::{Endpoint, EndpointAddr, endpoint::Connection};
use std::{collections::BTreeMap, time::Duration};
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
) {
    tokio::spawn(async move {
        let id = address.id.to_string();
        let result = tokio::time::timeout(Duration::from_secs(12), async {
            let connection = endpoint.connect(address, ALPN).await?;
            establish_room_connection(connection, true, hello, internal.clone()).await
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
pub(super) async fn establish_room_connection(
    connection: Connection,
    outgoing: bool,
    hello: RoomMessage,
    internal: mpsc::Sender<InternalRoomEvent>,
) -> Result<()> {
    let (mut send_stream, mut receive_stream) = if outgoing {
        connection.open_bi().await?
    } else {
        connection.accept_bi().await?
    };
    if outgoing {
        write_wire(&mut send_stream, &hello).await?;
    }
    let remote = read_wire(&mut receive_stream).await?;
    let (
        RoomMessage::Hello {
            secret: expected, ..
        },
        RoomMessage::Hello { secret, mut member },
    ) = (&hello, remote)
    else {
        bail!("Ожидалось приветствие");
    };
    ensure!(*expected == secret, "Приглашение не подходит к комнате");
    ensure!(
        member.address.id == connection.remote_id(),
        "Идентичность не совпала"
    );
    if !outgoing {
        write_wire(&mut send_stream, &hello).await?;
    }
    member.name = member.name.chars().take(40).collect();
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
