use super::*;
use crate::networking::room::{fixture_activity::handshakes, loopback_endpoint_builder};
use anyhow::{Context, ensure};
use std::{
    cell::Cell,
    net::{Ipv4Addr, SocketAddr},
};
use tokio::{
    net::UdpSocket,
    time::{Instant, timeout},
};

fn local_socket(endpoint: &Endpoint) -> Result<SocketAddr> {
    let sockets = endpoint.bound_sockets();
    ensure!(
        sockets.len() == 1 && sockets[0].ip().is_loopback(),
        "Expected a single loopback socket"
    );
    Ok(sockets[0])
}

async fn forward(
    bridge: &UdpSocket,
    host_socket: SocketAddr,
    guest_socket: SocketAddr,
    return_blocked: &Cell<bool>,
    dropped: &Cell<u64>,
) -> Result<()> {
    let mut packet = vec![0; 65536];
    loop {
        let (len, source) = bridge.recv_from(&mut packet).await?;
        let destination = if source == host_socket {
            guest_socket
        } else if source == guest_socket {
            if return_blocked.get() {
                dropped.set(dropped.get() + 1);
                continue;
            }
            host_socket
        } else {
            continue;
        };
        bridge.send_to(&packet[..len], destination).await?;
    }
}

#[tokio::test]
#[ignore = "Controlled loss of only the listener's UDP replies on a fixed local QUIC path"]
async fn classify_the_handshakes_when_only_the_return_direction_is_lost() -> Result<()> {
    let host = loopback_endpoint_builder()?.bind().await?;
    let guest = loopback_endpoint_builder()?
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?;
    let host_socket = local_socket(&host)?;
    let guest_socket = local_socket(&guest)?;
    let bridge = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let target = EndpointAddr::new(guest.id()).with_ip_addr(bridge.local_addr()?);
    let return_blocked = Cell::new(true);
    let dropped = Cell::new(0_u64);
    let experiment = async {
        let started = Instant::now();
        let receive = async {
            let attempt = timeout(CONNECT_TIMEOUT, guest.accept())
                .await?
                .context("Listener closed")?;
            let result = match timeout(CONNECT_TIMEOUT + Duration::from_secs(2), attempt).await {
                Ok(Ok(_)) => anyhow::bail!("Listener unexpectedly connected during one-way loss"),
                Ok(Err(error)) => handshakes::incoming(&error),
                Err(_) => ("still-pending", None),
            };
            Ok::<_, anyhow::Error>((result, started.elapsed()))
        };
        let dial = async { (connect(&host, target.clone()).await, started.elapsed()) };
        let ((dial, dial_at), listener) = tokio::join!(dial, receive);
        let (listener, listener_at) = listener?;
        let caller = handshakes::outgoing(&dial.unwrap_err());
        eprintln!(
            "one-way control host={caller:?} host_ms={} guest={listener:?} guest_ms={} dropped_replies={}",
            dial_at.as_millis(),
            listener_at.as_millis(),
            dropped.get()
        );
        ensure!(
            caller == ("campfire-connect-deadline", None) && dropped.get() > 0,
            "Expected the Campfire transport budget and observed listener replies"
        );

        return_blocked.set(false);
        let (connected, accepted) = timeout(CONNECT_TIMEOUT, async {
            tokio::join!(connect(&host, target), async {
                loop {
                    let incoming = guest
                        .accept()
                        .await
                        .context("Listener closed during retry")?;
                    if let Ok(connection) = incoming.await {
                        return Ok::<_, anyhow::Error>(connection);
                    }
                }
            })
        })
        .await?;
        let (connected, accepted) = (connected?, accepted?);
        let (sent, received) = timeout(Duration::from_secs(3), async {
            tokio::join!(
                async {
                    let mut stream = accepted.open_uni().await?;
                    stream.write_all(b"return restored").await?;
                    stream.finish()?;
                    Ok::<_, anyhow::Error>(())
                },
                async {
                    let mut stream = connected.accept_uni().await?;
                    Ok::<_, anyhow::Error>(stream.read_to_end(32).await?)
                }
            )
        })
        .await?;
        sent?;
        ensure!(received? == b"return restored");
        connected.close(0u32.into(), b"done");
        accepted.close(0u32.into(), b"done");
        eprintln!("one-way control same_ports_and_keys_retry=true");
        Ok(())
    };
    let result = tokio::select! { result = forward(&bridge, host_socket, guest_socket, &return_blocked, &dropped) => result, result = experiment => result };
    tokio::join!(host.close(), guest.close());
    result
}
