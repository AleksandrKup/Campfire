use super::{RecoveryObservation, RoomHandle, fixture_snapshot, stop};
use iroh::EndpointAddr;
use std::{
    net::{SocketAddr, UdpSocket},
    time::Duration,
};

pub(super) struct ReturnPath {
    pub(super) host: SocketAddr,
    pub(super) guest: SocketAddr,
    pub(super) guest_binding: SocketAddr,
}

pub(super) fn observed(
    host: &RoomHandle,
    guest: &super::FixtureSnapshot,
    advertised: &EndpointAddr,
) -> Result<ReturnPath, &'static str> {
    let host = fixture_snapshot(host, Duration::from_millis(500))?;
    let sample = guest
        .last_incoming
        .as_ref()
        .ok_or("no guest incoming attempt")?;
    eprintln!(
        "reverse incoming phase={} has_ip_source={} has_local_ip={}",
        sample.phase(),
        sample.peer.is_some(),
        sample.local.is_some()
    );
    let peer = sample.peer.ok_or("incoming attempt had no IP source")?;
    let local = sample.local.ok_or("incoming attempt had no local IP")?;
    let source_matches_binding = host.bound_sockets.iter().any(|bound| {
        bound.port() == peer.port()
            && bound.is_ipv4() == peer.is_ipv4()
            && (bound.ip().is_unspecified() || bound.ip() == peer.ip())
    });
    let source_is_advertised = advertised.ip_addrs().any(|hint| *hint == peer);
    let mut bindings = guest.bound_sockets.iter().filter(|bound| {
        bound.is_ipv4() == local.is_ipv4() && (bound.ip().is_unspecified() || bound.ip() == local)
    });
    let guest_binding = bindings.next();
    let unique = guest_binding.is_some() && bindings.next().is_none();
    eprintln!(
        "reverse incoming phase={} source_matches_host_binding={source_matches_binding} source_in_host_hints={source_is_advertised} source_loopback={} local_loopback={} guest_binding_unique={unique}",
        sample.phase(),
        peer.ip().is_loopback(),
        local.is_loopback()
    );
    if !source_matches_binding || !source_is_advertised || !unique {
        return Err("observed tuple does not identify both fixture endpoints");
    }
    let binding = *guest_binding.ok_or("no guest binding")?;
    Ok(ReturnPath {
        host: peer,
        guest: SocketAddr::new(local, binding.port()),
        guest_binding: binding,
    })
}

fn datagram_exchange(path: &ReturnPath) -> Result<(), &'static str> {
    // Rebind the synthetic endpoints' exact IP/ports only after both QUIC actors have stopped.
    let host = UdpSocket::bind(path.host).map_err(|_| "host tuple unavailable after QUIC close")?;
    let guest =
        UdpSocket::bind(path.guest).map_err(|_| "guest tuple unavailable after QUIC close")?;
    let challenge = rand::random::<[u8; 16]>();
    for (sender, receiver, destination, expected_source) in [
        (&guest, &host, path.host, path.guest),
        (&host, &guest, path.guest, path.host),
    ] {
        sender
            .send_to(&challenge, destination)
            .map_err(|_| "UDP probe send failed")?;
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err("UDP challenge expired");
            }
            receiver
                .set_read_timeout(Some(remaining))
                .map_err(|_| "UDP probe timer unavailable")?;
            let mut buffer = [0; 2048];
            let (bytes, source) = receiver
                .recv_from(&mut buffer)
                .map_err(|_| "UDP probe receive failed")?;
            if buffer[..bytes] != challenge {
                continue;
            }
            if source != expected_source {
                return Err("UDP challenge source mismatch");
            }
            break;
        }
    }
    Ok(())
}

pub(super) fn finish(
    host: RoomHandle,
    guest: RoomHandle,
    measurement: Option<super::return_transmits::Measurement>,
    handshakes: Option<&crate::networking::room::fixture_activity::handshakes::Pair>,
    room_result: Result<(), String>,
) -> Result<(), String> {
    if let Some(pair) = handshakes {
        pair.finish(room_result.is_err());
    }
    stop(host);
    stop(guest);
    if let Some(measurement) = measurement {
        let route = measurement.route;
        let result = route.as_ref().map_err(|&e| e).and_then(datagram_exchange);
        let strict_result =
            route.and_then(|path| super::strict_udp::compare(&path, measurement.exact_error_shape));
        eprintln!("return strict-udp setup={strict_result:?}");
        eprintln!(
            "observed-tuple room_ok={} post_close_udp={result:?}",
            room_result.is_ok()
        );
        room_result?;
        result.map_err(str::to_owned)?;
        strict_result.map_err(str::to_owned)?;
        measurement.coverage.map_err(str::to_owned)?;
    } else {
        room_result?;
    }
    Ok(())
}

#[test]
#[ignore = "Inspect the incoming QUIC tuple and compare ordinary UDP on its exact ports after room closure"]
fn listener_handshake_and_post_close_udp() {
    let trace = super::return_transmits::TransmitTrace::install().unwrap();
    let mut failed = 0;
    for round in 1..=12 {
        eprintln!("observed-tuple round={round}/12");
        if let Err(reason) =
            super::run_guest_recovery(true, RecoveryObservation::IncomingTuple(&trace))
        {
            failed += 1;
            eprintln!("observed-tuple round failed: {reason}");
        }
    }
    assert_eq!(failed, 0, "See separate room and post-close UDP outcomes");
}
