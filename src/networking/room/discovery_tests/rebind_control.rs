use super::Fixture;
use anyhow::{Result, bail, ensure};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use std::{path::Path, time::Duration};

#[derive(Clone, Copy, Debug)]
enum RouteSource {
    Saved,
    Current,
}

#[tokio::test]
#[ignore = "Native direct-only QUIC restart/rebind A/B; synthetic peers, no room admission"]
async fn saved_and_current_routes_after_network_change() -> Result<()> {
    let fixture = Fixture::new();
    let host = bind(&fixture.settings("transport-host"), &SecretKey::generate()).await?;
    let guest_settings = fixture.settings("transport-guest");
    let guest_key = SecretKey::generate();
    let result = async {
        // Alternating blocks distinguish cached-route failures from a general
        // transport failure, without changing addresses or network settings.
        for source in [
            RouteSource::Saved,
            RouteSource::Current,
            RouteSource::Saved,
            RouteSource::Current,
        ] {
            for round in 1..=6 {
                eprintln!("direct rebind {source:?} round {round}/6: initial connection");
                let guest = bind(&guest_settings, &guest_key).await?;
                // Match the room hello: the advertised address is captured
                // before this member starts its first outgoing connection.
                let saved = guest.addr();
                let warmed = exchange(&guest, &host, host.addr()).await;
                guest.close().await;
                drop(guest);
                warmed?;

                let guest = bind(&guest_settings, &guest_key).await?;
                let recovered = async {
                    let current = guest.addr();
                    ensure!(
                        saved.id == current.id,
                        "Synthetic identity changed on restart"
                    );
                    ensure!(
                        !saved.addrs.is_empty() && !current.addrs.is_empty(),
                        "No direct address hints"
                    );
                    eprintln!(
                        "direct rebind {source:?} round {round}/6: saved={}, current={}, shared={}",
                        saved.addrs.len(),
                        current.addrs.len(),
                        saved.addrs.intersection(&current.addrs).count()
                    );
                    host.network_change().await;
                    let target = match source {
                        RouteSource::Saved => saved,
                        RouteSource::Current => current,
                    };
                    exchange(&host, &guest, target).await
                }
                .await;
                guest.close().await;
                drop(guest);
                recovered?;
                eprintln!("direct rebind {source:?} round {round}/6: passed");
            }
        }
        Ok(())
    }
    .await;
    host.close().await;
    result
}

async fn bind(settings: &Path, identity: &SecretKey) -> Result<Endpoint> {
    crate::networking::binding::bind_profile_endpoint(
        settings,
        identity.clone(),
        super::super::ALPN,
        crate::networking::mode::EndpointMode::LocalNetwork,
        crate::networking::binding::ServiceKind::Room,
    )
    .await
    .map_err(|_| anyhow::anyhow!("Direct control could not bind its saved ports"))
}

async fn exchange(initiator: &Endpoint, listener: &Endpoint, target: EndpointAddr) -> Result<()> {
    let mut phase = "transport";
    let outcome = tokio::time::timeout(Duration::from_secs(15), async {
        let accept = async {
            listener
                .accept()
                .await
                .ok_or_else(|| anyhow::anyhow!("Listener closed"))?
                .await
                .map_err(anyhow::Error::from)
        };
        let connect = async {
            initiator
                .connect(target, super::super::ALPN)
                .await
                .map_err(anyhow::Error::from)
        };
        let (outgoing, incoming) = tokio::try_join!(connect, accept)?;
        phase = "bidirectional data";
        let result = async {
            for (sender, receiver) in [(&outgoing, &incoming), (&incoming, &outgoing)] {
                let send = async {
                    let mut stream = sender.open_uni().await?;
                    stream.write_all(b"direct rebind control").await?;
                    stream.finish()?;
                    Ok::<_, anyhow::Error>(())
                };
                let receive = async {
                    let mut stream = receiver.accept_uni().await?;
                    ensure!(
                        stream.read_to_end(64).await? == b"direct rebind control",
                        "Payload mismatch"
                    );
                    Ok::<_, anyhow::Error>(())
                };
                tokio::try_join!(send, receive)?;
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        outgoing.close(0u32.into(), b"control finished");
        incoming.close(0u32.into(), b"control finished");
        result
    })
    .await;
    match outcome {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => bail!("Direct rebind control failed during {phase}"),
        Err(_) => bail!("Direct rebind control timed out during {phase}"),
    }
}
