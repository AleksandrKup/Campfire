use super::Fixture;
use anyhow::{Result, bail, ensure};
use iroh::{Endpoint, EndpointAddr, SecretKey, TransportAddr};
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

#[tokio::test]
#[ignore = "Isolated fresh native endpoint pairs with and without host network notification"]
async fn fresh_pairs_compare_network_change_after_guest_rebind() -> Result<()> {
    let mut failures = [0; 2];
    for pair in 1..=12 {
        for notify in [pair % 2 == 0, pair % 2 != 0] {
            let fixture = Fixture::new();
            let host_settings = fixture.settings("host");
            let host_identity = SecretKey::generate();
            let host = bind(&host_settings, &host_identity).await?;
            let guest_settings = fixture.settings("guest");
            let identity = SecretKey::generate();
            let guest = bind(&guest_settings, &identity).await?;
            let saved = guest.addr();
            let sockets = guest.bound_sockets();
            let warmed = exchange(&guest, &host, host.addr()).await;
            guest.close().await;
            drop(guest);
            let observed = match warmed {
                Ok(path) => path,
                Err(error) => {
                    host.close().await;
                    bail!("Initial exchange failed at pair {pair} notify={notify}: {error}");
                }
            };
            let guest = bind(&guest_settings, &identity).await?;
            let current = guest.addr();
            let current_sockets = guest.bound_sockets();
            let shared_sockets = sockets
                .iter()
                .filter(|socket| current_sockets.contains(socket))
                .count();
            eprintln!(
                "fresh pair {pair} notify={notify}: hints={}/{}/{}, sockets={}/{}/{}, observed_in_saved={:?}, observed_in_current={:?}",
                saved.addrs.len(),
                current.addrs.len(),
                saved.addrs.intersection(&current.addrs).count(),
                sockets.len(),
                current_sockets.len(),
                shared_sockets,
                observed.as_ref().map(|path| saved.addrs.contains(path)),
                observed.as_ref().map(|path| current.addrs.contains(path)),
            );
            if sockets.is_empty()
                || shared_sockets != sockets.len()
                || shared_sockets != current_sockets.len()
                || saved.id != current.id
            {
                guest.close().await;
                host.close().await;
                bail!("Restart did not preserve the guest identity and bound sockets");
            }
            if notify {
                host.network_change().await;
            }
            let recovered = exchange(&host, &guest, saved.clone()).await;
            if let Err(error) = recovered {
                failures[usize::from(notify)] += 1;
                eprintln!("fresh pair {pair} notify={notify}: {error}");
                let retry = exchange(&host, &guest, saved.clone()).await;
                let host_sockets = host.bound_sockets();
                host.close().await;
                drop(host);
                match retry {
                    Ok(_) => eprintln!("fresh pair {pair}: same-host retry succeeded"),
                    Err(error) => {
                        eprintln!("fresh pair {pair}: same-host retry: {error}");
                        let reopened = bind(&host_settings, &host_identity).await?;
                        let rebound = reopened.bound_sockets();
                        ensure!(
                            !host_sockets.is_empty()
                                && host_sockets.len() == rebound.len()
                                && host_sockets.iter().all(|socket| rebound.contains(socket)),
                            "Host did not reopen its saved sockets"
                        );
                        let result = exchange(&reopened, &guest, saved).await;
                        reopened.close().await;
                        match result {
                            Ok(_) => eprintln!("fresh pair {pair}: reopened host succeeded"),
                            Err(error) => eprintln!("fresh pair {pair}: reopened host: {error}"),
                        }
                    }
                }
            } else {
                host.close().await;
            }
            guest.close().await;
        }
    }
    eprintln!(
        "fresh-pair failures without notification={}/12, with notification={}/12",
        failures[0], failures[1]
    );
    ensure!(failures == [0, 0], "A reverse QUIC exchange failed");
    Ok(())
}

async fn exchange(
    initiator: &Endpoint,
    listener: &Endpoint,
    target: EndpointAddr,
) -> Result<Option<TransportAddr>> {
    let before_dial = SocketActivity::read(initiator);
    let before_accept = SocketActivity::read(listener);
    let mut phase = "transport";
    let mut dial_phase = "connect";
    let mut accept_phase = "await-incoming";
    let outcome = tokio::time::timeout(Duration::from_secs(15), async {
        let accept = async {
            let incoming = listener
                .accept()
                .await
                .ok_or_else(|| anyhow::anyhow!("Listener closed"))?;
            accept_phase = "handshake";
            let connection = incoming.await?;
            accept_phase = "connected";
            Ok::<_, anyhow::Error>(connection)
        };
        let connect = async {
            let connection = initiator.connect(target, super::super::ALPN).await?;
            dial_phase = "connected";
            Ok::<_, anyhow::Error>(connection)
        };
        let (outgoing, incoming) = tokio::try_join!(connect, accept)?;
        let result = async {
            for (sender, receiver, direction) in [
                (&outgoing, &incoming, "caller-to-listener"),
                (&incoming, &outgoing, "listener-to-caller"),
            ] {
                phase = direction;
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
            let paths = incoming.paths();
            let observed = paths
                .iter()
                .find(|path| path.is_selected())
                .map(|path| path.remote_addr().clone());
            Ok::<_, anyhow::Error>(observed)
        }
        .await;
        outgoing.close(0u32.into(), b"control finished");
        incoming.close(0u32.into(), b"control finished");
        result
    })
    .await;
    let failure = match outcome {
        Ok(Ok(observed)) => return Ok(observed),
        Ok(Err(_)) => "failed",
        Err(_) => "timed out",
    };
    let caller = before_dial.delta(initiator);
    let receiver = before_accept.delta(listener);
    bail!(
        "Direct rebind control {failure} during {phase}, dial={dial_phase}, accept={accept_phase}, caller={caller:?}, listener={receiver:?}"
    )
}

#[derive(Debug)]
struct SocketActivity {
    sent_v4: u64,
    sent_v6: u64,
    received_v4: u64,
    received_v6: u64,
    link_changes: u64,
}

impl SocketActivity {
    fn read(endpoint: &Endpoint) -> Self {
        let socket = &endpoint.metrics().socket;
        Self {
            sent_v4: socket.send_ipv4.get(),
            sent_v6: socket.send_ipv6.get(),
            received_v4: socket.recv_data_ipv4.get(),
            received_v6: socket.recv_data_ipv6.get(),
            link_changes: socket.actor_link_change.get(),
        }
    }

    fn delta(&self, endpoint: &Endpoint) -> Self {
        let end = Self::read(endpoint);
        Self {
            sent_v4: end.sent_v4.saturating_sub(self.sent_v4),
            sent_v6: end.sent_v6.saturating_sub(self.sent_v6),
            received_v4: end.received_v4.saturating_sub(self.received_v4),
            received_v6: end.received_v6.saturating_sub(self.received_v6),
            link_changes: end.link_changes.saturating_sub(self.link_changes),
        }
    }
}

#[tokio::test]
#[ignore = "Calibrate transport counters on two synthetic endpoints and a local silent UDP socket"]
async fn silent_route_distinguishes_outgoing_bytes_from_listener_activity() -> Result<()> {
    let caller = super::super::loopback_endpoint_builder()?
        .alpns(vec![super::super::ALPN.to_vec()])
        .bind()
        .await?;
    let listener = super::super::loopback_endpoint_builder()?
        .alpns(vec![super::super::ALPN.to_vec()])
        .bind()
        .await?;
    let silent = std::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    let target = EndpointAddr::new(listener.id()).with_ip_addr(silent.local_addr()?);
    let before_caller = SocketActivity::read(&caller);
    let before_listener = SocketActivity::read(&listener);
    let error = exchange(&caller, &listener, target).await.unwrap_err();
    eprintln!("silent route control: {error}");
    let sent = before_caller.delta(&caller);
    let received = before_listener.delta(&listener);
    ensure!(sent.sent_v4 > 0 && received.received_v4 == 0 && received.received_v6 == 0);
    let before_listener = SocketActivity::read(&listener);
    let recovered = exchange(&caller, &listener, listener.addr()).await;
    let received = before_listener.delta(&listener);
    listener.close().await;
    caller.close().await;
    recovered?;
    ensure!(received.received_v4 > 0 || received.received_v6 > 0);
    Ok(())
}
