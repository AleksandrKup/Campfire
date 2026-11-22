use super::{ALPN, Connection, Duration, Endpoint, EndpointAddr, Result};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) async fn connect(endpoint: &Endpoint, address: EndpointAddr) -> Result<Connection> {
    connect_with_budget(endpoint, address, CONNECT_TIMEOUT).await
}

async fn connect_with_budget(
    endpoint: &Endpoint,
    address: EndpointAddr,
    budget: Duration,
) -> Result<Connection> {
    // Address lookup and QUIC setup must not consume the separate time given
    // to a person deciding whether to admit a new member into the room.
    Ok(tokio::time::timeout(budget, endpoint.connect(address, ALPN)).await??)
}

#[cfg(test)]
mod one_way_fixture;

#[cfg(test)]
mod lookup_fixture;

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[tokio::test]
    async fn a_silent_transport_expires_and_a_fresh_attempt_remains_usable() -> Result<()> {
        let server = crate::networking::room::loopback_endpoint_builder()?
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await?;
        let client = crate::networking::room::loopback_endpoint_builder()?
            .bind()
            .await?;
        let budget = Duration::from_millis(250);
        let first = tokio::time::timeout(
            Duration::from_secs(2),
            connect_with_budget(&client, server.addr(), budget),
        )
        .await
        .expect("The silent transport held the room attempt beyond its transport budget");
        let error = first.unwrap_err();
        assert!(error.is::<tokio::time::error::Elapsed>());
        assert_eq!(
            crate::networking::room::fixture_activity::handshakes::outgoing(&error),
            ("campfire-connect-deadline", None)
        );

        // Discard the unaccepted first Initial; the retry uses the same keys
        // and endpoints rather than changing identity or rebinding a port.
        if let Ok(Some(incoming)) =
            tokio::time::timeout(Duration::from_millis(250), server.accept()).await
        {
            incoming.refuse();
        }
        let (accepted, connected) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(
                async {
                    loop {
                        let incoming = server.accept().await.context("Server endpoint closed")?;
                        // Cancelled handshakes can already be queued at the
                        // acceptor; only a completed handshake is a retry.
                        if let Ok(connection) = incoming.await {
                            break Ok::<_, anyhow::Error>(connection);
                        }
                    }
                },
                connect_with_budget(&client, server.addr(), Duration::from_secs(2))
            )
        })
        .await?;
        let accepted = accepted.context("Fresh incoming transport")?;
        let connected = connected.context("Fresh outgoing transport")?;
        // The setup budget must never become a lifetime limit on a live link
        // (or on the subsequent manual room-admission decision).
        tokio::time::sleep(budget * 2).await;
        let (sent, received) = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                async {
                    let mut stream = connected.open_uni().await?;
                    stream.write_all(b"after transport deadline").await?;
                    stream.finish()?;
                    Ok::<_, anyhow::Error>(())
                },
                async {
                    let mut stream = accepted.accept_uni().await?;
                    assert_eq!(stream.read_to_end(64).await?, b"after transport deadline");
                    Ok::<_, anyhow::Error>(())
                }
            )
        })
        .await?;
        sent?;
        received?;
        client.close().await;
        server.close().await;
        Ok(())
    }
}
