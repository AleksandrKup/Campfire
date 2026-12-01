use super::*;
use campfire_application::{room::notice::Notice, session::Identity};
use campfire_infrastructure::profile_keys;
use std::{net::UdpSocket, time::Instant};

pub(crate) fn an_offline_discovery_peer_does_not_report_room_failure_while_the_creator_is_connected()
 {
    let fixture = Fixture::new();
    let guest_settings = fixture.settings("healthy-guest");
    let departed_settings = fixture.settings("departed");
    let mut identities = [iroh::SecretKey::generate(), iroh::SecretKey::generate()];
    identities.sort_by_key(iroh::SecretKey::public);
    // Make the healthy guest the preferred initiator so this test measures
    // the transport deadline without waiting for the separate reverse dial.
    let key_name = profile_keys::filename(Identity::Room);
    std::fs::write(departed_settings.join(key_name), identities[0].to_bytes()).unwrap();
    std::fs::write(guest_settings.join(key_name), identities[1].to_bytes()).unwrap();

    let host = connect(&fixture.settings("healthy-host"), "Host", None);
    let (invitation, _) = ready(&host);
    let guest = connect(&guest_settings, "Guest", Some(invitation.clone()));
    let (_, guest_id) = ready(&guest);
    approve(&host, &guest_id);
    members(&host, 2);
    members(&guest, 2);

    let departed = connect(&departed_settings, "Departed", Some(invitation));
    let (_, departed_id) = ready(&departed);
    approve(&host, &departed_id);
    members(&host, 3);
    members(&guest, 3);
    members(&departed, 3);
    let addresses = fixture_snapshot(&departed, Duration::from_secs(1))
        .unwrap()
        .bound_sockets;
    stop(departed);
    members(&host, 2);
    members(&guest, 2);

    // Hold every old listening socket without answering QUIC. This produces a
    // real transport deadline rather than relying on the OS's ICMP timing.
    let blackholes: Vec<_> = addresses
        .into_iter()
        .map(|address| {
            let socket = UdpSocket::bind(address).unwrap();
            socket.set_nonblocking(true).unwrap();
            socket
        })
        .collect();
    guest
        .commands
        .blocking_send(Command::NetworkChanged)
        .unwrap();
    let started = Instant::now();
    let mut saw_attempt = false;
    let mut saw_completion = false;
    let mut datagrams = 0;
    let mut errors = Vec::new();
    let mut buffer = [0u8; 2048];
    // One refresh interval plus the unchanged 15-second connect budget.
    while started.elapsed() < Duration::from_secs(22) {
        let snapshot = fixture_snapshot(&guest, Duration::from_millis(500)).unwrap();
        assert!(
            snapshot.phase.contains("members=2"),
            "The healthy creator link was lost"
        );
        saw_attempt |= snapshot.phase.contains("Transport");
        saw_completion |= saw_attempt && snapshot.phase.contains("outgoing=[]");
        for event in guest.events.try_iter() {
            if let Event::Status(status) = event
                && status != Notice::Clear
            {
                errors.push(status);
            }
        }
        for socket in &blackholes {
            while socket.recv(&mut buffer).is_ok() {
                datagrams += 1;
            }
        }
        if saw_completion {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    message(&host, &guest, "Healthy chat after background failure");
    message(&guest, &host, "The creator is still connected");
    stop(host);
    members(&guest, 1);
    guest
        .commands
        .blocking_send(Command::NetworkChanged)
        .unwrap();
    let disconnected_at = Instant::now();
    let mut reported_when_disconnected = false;
    while disconnected_at.elapsed() < Duration::from_secs(22) {
        if let Ok(Event::Status(Notice::Connection(_, _))) =
            guest.events.recv_timeout(Duration::from_millis(100))
        {
            reported_when_disconnected = true;
            break;
        }
    }
    stop(guest);
    drop(blackholes);
    assert!(
        saw_attempt && saw_completion && datagrams > 0,
        "The silent peer was not dialed to completion"
    );
    assert!(
        errors.is_empty(),
        "An optional background dial reported a room failure: {errors:?}"
    );
    assert!(
        reported_when_disconnected,
        "Connection failure disappeared while no peer was connected"
    );
}
