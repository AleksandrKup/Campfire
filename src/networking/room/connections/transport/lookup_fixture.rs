//! Local control for stale application hints, without public DNS or relay.
use super::*;
use anyhow::{Context, ensure};
use iroh::{SecretKey, address_lookup::memory::MemoryLookup};
use n0_future::{StreamExt, boxed::BoxStream};
use std::{net::Ipv4Addr, time::Instant};

async fn local_endpoint(identity: SecretKey, lookup: MemoryLookup) -> Result<Endpoint> {
    Ok(crate::networking::room::loopback_endpoint_builder()?
        .clear_ip_transports()
        .bind_addr((Ipv4Addr::LOCALHOST, 0))?
        .secret_key(identity)
        .alpns(vec![ALPN.to_vec()])
        .address_lookup(lookup)
        .bind()
        .await?)
}

async fn exchange(
    client: &Endpoint,
    host: &Endpoint,
    old_hint: EndpointAddr,
) -> Result<(Connection, Connection)> {
    tokio::time::timeout(Duration::from_secs(4), async {
        let (outgoing, incoming) = tokio::join!(
            connect_with_budget(client, old_hint, Duration::from_secs(3)),
            async {
                host.accept()
                    .await
                    .context("Host closed")?
                    .await
                    .context("Accept")
            }
        );
        let outgoing = outgoing.context("Connect with stale application hints")?;
        let incoming = incoming?;
        ensure!(outgoing.remote_id() == host.id() && incoming.remote_id() == client.id());
        outgoing.send_datagram(b"lookup-address-control".as_slice().into())?;
        ensure!(incoming.read_datagram().await?.as_ref() == b"lookup-address-control");
        incoming.send_datagram(b"return".as_slice().into())?;
        ensure!(outgoing.read_datagram().await?.as_ref() == b"return");
        Ok((outgoing, incoming))
    })
    .await
    .context("Local lookup exchange deadline")?
}

#[tokio::test]
#[ignore = "Explicit local address-lookup control, no public services, GUI or audio devices"]
async fn a_surviving_endpoint_uses_fresh_lookup_after_host_address_change() -> Result<()> {
    run_lookup_control(false, true).await
}

#[derive(Debug)]
struct HangingLookup;

impl iroh::address_lookup::AddressLookup for HangingLookup {
    fn resolve(
        &self,
        _: iroh::EndpointId,
    ) -> Option<BoxStream<Result<iroh::address_lookup::Item, iroh::address_lookup::Error>>> {
        Some(n0_future::stream::pending().boxed())
    }
}

#[tokio::test]
#[ignore = "Local stale lookup regression with one unresponsive service; no public DNS or relay"]
async fn a_surviving_endpoint_refreshes_addresses_when_another_lookup_service_is_stuck()
-> Result<()> {
    let bounded = std::env::var("CAMPFIRE_TEST_UNBOUNDED_LOOKUP").as_deref() != Ok("1");
    run_lookup_control(true, bounded).await
}

async fn run_lookup_control(hanging: bool, bounded: bool) -> Result<()> {
    let identity = SecretKey::generate();
    let lookup = MemoryLookup::new();
    let client = local_endpoint(SecretKey::generate(), lookup.clone()).await?;
    if hanging {
        if bounded {
            client
                .address_lookup()?
                .add(crate::networking::address_lookup::BoundedLookup::new(
                    HangingLookup,
                    crate::networking::address_lookup::RESOLVE_DEADLINE,
                ));
        } else {
            // Explicit negative control, only available in this opt-in fixture.
            client.address_lookup()?.add(HangingLookup);
        }
    }
    let client_id = client.id();
    let mut host = local_endpoint(identity.clone(), MemoryLookup::new()).await?;
    let mut address = host.addr();
    lookup.set_endpoint_info(address.clone());
    let mut connection = exchange(&client, &host, address.clone()).await?;

    // First recover without an interrupted attempt, then after one/two dial
    // deadlines against the old address. The client endpoint never changes.
    for cancelled_attempts in 0..3 {
        let stale_hint = address.clone();
        host.close().await;
        tokio::time::timeout(Duration::from_secs(3), connection.0.closed()).await?;
        drop(connection);
        for _ in 0..cancelled_attempts {
            let failed =
                connect_with_budget(&client, stale_hint.clone(), Duration::from_millis(200)).await;
            ensure!(failed.is_err(), "Closed old address unexpectedly connected");
        }
        host = local_endpoint(identity.clone(), MemoryLookup::new()).await?;
        address = host.addr();
        ensure!(
            address.id == stale_hint.id && address.addrs != stale_hint.addrs,
            "Control needs the same identity on a changed address"
        );
        lookup.set_endpoint_info(address.clone());
        let started = Instant::now();
        let mut dials = 0;
        connection = loop {
            dials += 1;
            match exchange(&client, &host, stale_hint.clone()).await {
                Ok(connection) => break connection,
                Err(_) if hanging && started.elapsed() < Duration::from_secs(18) => {},
                Err(error) => return Err(error).with_context(|| format!(
                    "Recover after {cancelled_attempts} cancelled attempts, bounded={bounded}, dials={dials}"
                )),
            }
        };
        ensure!(client.id() == client_id);
        println!(
            "Fresh lookup recovery passed: cancelled_attempts={cancelled_attempts}, bounded={bounded}, dials={dials}, elapsed_ms={:.3}, client endpoint unchanged, bidirectional datagrams verified",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    host.close().await;
    client.close().await;
    Ok(())
}
