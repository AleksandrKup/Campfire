use super::super::{
    ALPN, InternalRoomEvent, Member, Presence, loopback_endpoint_builder, protocol::RoomMessage,
};
use super::{
    ConnectedPeers, acknowledge_candidate, contact_needs_retry, event_uses_active_connection,
    own_address_needs_retry, peers::prefer_replacement,
};
use anyhow::Result;
use iroh::endpoint::Side;
use std::time::Duration;
use tokio::sync::mpsc;

pub(crate) async fn orphaned_common_member_announces_despite_a_lower_connected_key() -> Result<()> {
    super::peers::tests::orphaned_common_member_announces_despite_a_lower_connected_key().await
}

pub(crate) fn a_full_peer_queue_retries_the_current_contact_and_stops_after_disconnect() {
    let id = iroh::SecretKey::generate().public();
    let previous = iroh::EndpointAddr::new(id);
    let current = previous
        .clone()
        .with_ip_addr(([127, 0, 0, 1], 41002).into());
    let (sender, mut receiver) = mpsc::channel(1);
    assert!(!contact_needs_retry(&sender, &previous));
    assert!(contact_needs_retry(&sender, &current));
    assert!(
        matches!(receiver.try_recv(), Ok(RoomMessage::Contact(address)) if address == previous)
    );
    assert!(!contact_needs_retry(&sender, &current));
    assert!(matches!(receiver.try_recv(), Ok(RoomMessage::Contact(address)) if address == current));
    drop(receiver);
    assert!(!contact_needs_retry(&sender, &current));
}

pub(crate) fn a_full_peer_queue_retries_the_latest_own_address_without_stale_metadata() {
    let id = iroh::SecretKey::generate().public();
    let mut own = Member {
        structured_calls: true,
        name: "Fixture".into(),
        address: iroh::EndpointAddr::new(id).with_ip_addr(([127, 0, 0, 1], 41001).into()),
        presence: Presence::default(),
        contact: None,
    };
    let (sender, mut receiver) = mpsc::channel(1);
    sender.try_send(RoomMessage::Watch(true)).unwrap();
    assert!(own_address_needs_retry(&sender, &own));
    // A second mapping change must replace the queued retry, not replay an old port.
    own.address = iroh::EndpointAddr::new(id).with_ip_addr(([127, 0, 0, 1], 41002).into());
    assert!(own_address_needs_retry(&sender, &own));
    assert!(matches!(receiver.try_recv(), Ok(RoomMessage::Watch(true))));
    assert!(!own_address_needs_retry(&sender, &own));
    let Ok(RoomMessage::Roster(members)) = receiver.try_recv() else {
        panic!("The current address was not delivered after the queue drained");
    };
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].address, own.address);
    assert!(members[0].contact.is_none());
    drop(receiver);
    assert!(!own_address_needs_retry(&sender, &own));
}

pub(crate) async fn cancelled_candidate_preserves_live_link_and_old_events_are_rejected()
-> Result<()> {
    let host = loopback_endpoint_builder()?
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?;
    let guest = loopback_endpoint_builder()?.bind().await?;
    let replacement = loopback_endpoint_builder()?.bind().await?;
    let scenario = tokio::time::timeout(Duration::from_secs(8), async {
        let (incoming, outgoing) = tokio::join!(
            async { host.accept().await.unwrap().await.unwrap() },
            guest.connect(host.addr(), ALPN)
        );
        let outgoing = outgoing?;
        let (candidate, replacement_outgoing) = tokio::join!(
            async { host.accept().await.unwrap().await.unwrap() },
            replacement.connect(host.addr(), ALPN)
        );
        let replacement_outgoing = replacement_outgoing?;
        let (accepted, receiver) = tokio::sync::oneshot::channel();
        drop(receiver);
        assert!(!acknowledge_candidate(
            &candidate,
            Some(&incoming),
            accepted,
            (),
        ));
        assert!(incoming.close_reason().is_none());
        assert!(outgoing.close_reason().is_none());
        let (written, received) = tokio::join!(
            async {
                let mut stream = outgoing.open_uni().await?;
                stream.write_all(b"original link still works").await?;
                stream.finish()?;
                Ok::<_, anyhow::Error>(())
            },
            async {
                let mut stream = incoming.accept_uni().await?;
                assert_eq!(stream.read_to_end(64).await?, b"original link still works");
                Ok::<_, anyhow::Error>(())
            }
        );
        written?;
        received?;

        // Activate a different live connection, then deliver queued state
        // events from the old reader. Every control message uses this gate.
        let (new_incoming, new_outgoing) = tokio::join!(
            async { host.accept().await.unwrap().await.unwrap() },
            replacement.connect(host.addr(), ALPN)
        );
        let new_outgoing = new_outgoing?;
        let (accepted, receiver) = tokio::sync::oneshot::channel();
        assert!(acknowledge_candidate(
            &new_incoming,
            Some(&incoming),
            accepted,
            (),
        ));
        receiver.await?;
        assert!(incoming.close_reason().is_some());
        let member = Member {
            structured_calls: true,
            name: "Fixture".into(),
            address: replacement.addr(),
            presence: Presence::default(),
            contact: None,
        };
        let id = member.address.id.to_string();
        let (sender, _receiver) = mpsc::channel(8);
        let mut peers = ConnectedPeers::new();
        peers.insert(id.clone(), (member, new_incoming.clone(), sender));
        for message in [
            RoomMessage::Watch(false),
            RoomMessage::Presence(Presence::default()),
            RoomMessage::Roster(Vec::new()),
        ] {
            let stale =
                InternalRoomEvent::Received(id.clone(), incoming.stable_id(), message.clone());
            assert!(!event_uses_active_connection(&stale, &peers));
            let active = InternalRoomEvent::Received(id.clone(), new_incoming.stable_id(), message);
            assert!(event_uses_active_connection(&active, &peers));
            peers.clear();
            assert!(!event_uses_active_connection(&active, &peers));
            // Restore the current connection for the next message type.
            let (sender, _receiver) = mpsc::channel(8);
            peers.insert(
                id.clone(),
                (
                    Member {
                        structured_calls: true,
                        name: "Fixture".into(),
                        address: replacement.addr(),
                        presence: Presence::default(),
                        contact: None,
                    },
                    new_incoming.clone(),
                    sender,
                ),
            );
        }
        new_incoming.close(0u32.into(), b"access revoked");
        let queued =
            InternalRoomEvent::Received(id, new_incoming.stable_id(), RoomMessage::Watch(true));
        assert!(!event_uses_active_connection(&queued, &peers));
        drop((outgoing, replacement_outgoing, new_outgoing));
        Ok::<_, anyhow::Error>(())
    })
    .await;
    tokio::join!(host.close(), guest.close(), replacement.close());
    scenario??;
    Ok(())
}

pub(crate) fn crossed_dials_choose_the_same_connection_at_both_ends() {
    use super::super::continuity::Visit;
    let first = Visit::fresh();
    let moved = first.next();
    let returned = moved.next();
    assert_eq!(Visit::prefers(Some(moved), Some(first)), Some(true));
    assert_eq!(Visit::prefers(Some(first), Some(returned)), Some(false));
    assert_eq!(Visit::prefers(Some(moved), Some(returned)), Some(false));
    assert_eq!(Visit::prefers(Some(moved), Some(moved)), None);
    assert_eq!(Visit::prefers(None, Some(moved)), None);
    assert_eq!(Visit::prefers(Some(returned), Some(Visit::fresh())), None);

    let [mut high, mut low] = std::array::from_fn(|_| iroh::SecretKey::generate().public());
    if low > high {
        std::mem::swap(&mut high, &mut low);
    }
    let mut claims = super::peers::RosterClaims::default();
    let setup = std::sync::Arc::new(Side::Client);
    let other = std::sync::Arc::new(Side::Server);
    assert!(claims.acquire(high, low, Some(first), None, Some(&setup)));
    assert!(!claims.acquire(high, low, Some(first), None, Some(&other)));
    assert!(claims.acquire(low, high, Some(first), None, Some(&other)));
    drop(setup); // A cancelled or timed-out exchange does not block retry.
    assert!(claims.acquire(high, low, Some(first), None, Some(&other)));
    drop(other);
    let next = std::sync::Arc::new(Side::Client);
    assert!(!claims.acquire(high, low, Some(first), Some(first), Some(&next)));
    assert!(claims.acquire(high, low, Some(moved), Some(first), Some(&next)));
    assert!(claims.acquire(high, low, None, None, Some(&next)));
    // A previous one-stream implementation may activate on hello.
    assert!(claims.acquire(high, low, Some(first), Some(first), None));
    // NetworkChanged invalidates pending dials even if a stale confirmation
    // remains in the queue, while incoming setups stay valid.
    let incoming = std::sync::Arc::new(Side::Server);
    claims.cancel_outgoing();
    assert!(claims.acquire(high, low, Some(moved), None, Some(&incoming)));
    // A delayed setup on the previous device cannot displace this visit.
    let delayed = std::sync::Arc::new(Side::Server);
    assert!(claims.acquire(high, low, Some(first), None, Some(&delayed)));
    claims.cancel_outgoing();
    assert!(!claims.acquire(high, low, Some(moved), None, Some(&next)));

    let opposite = |side| match side {
        Side::Client => Side::Server,
        Side::Server => Side::Client,
    };
    for current in [Side::Client, Side::Server] {
        for candidate in [Side::Client, Side::Server] {
            // The new device takes over even on the same dial side. A
            // delayed hello from its predecessor cannot win the tie-break.
            assert!(prefer_replacement(
                "b",
                "a",
                (current, Some(first)),
                (candidate, Some(moved))
            ));
            assert!(!prefer_replacement(
                "b",
                "a",
                (current, Some(returned)),
                (candidate, Some(moved))
            ));
            let higher =
                prefer_replacement("b", "a", (current, Some(first)), (candidate, Some(first)));
            let lower = prefer_replacement(
                "a",
                "b",
                (opposite(current), None),
                (opposite(candidate), None),
            );
            assert_eq!(higher, lower);
            assert_eq!(higher, current == Side::Server && candidate == Side::Client);
        }
    }
}
