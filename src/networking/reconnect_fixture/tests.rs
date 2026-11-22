use super::*;

#[test]
fn incoming_attempts_keep_unresolved_identity_private_and_redact_addresses() {
    let trace = Trace::new(Instant::now());
    let local = iroh::SecretKey::generate().public();
    let relay = "https://incoming.relay.invalid./"
        .parse::<RelayUrl>()
        .unwrap();
    IncomingHandshake::begin(
        trace.incoming_operation(local),
        &TransportAddr::Relay(relay),
    )
    .failed("identity-handshake-error");
    drop(IncomingHandshake::begin(
        trace.incoming_operation(local),
        &TransportAddr::Ip("127.0.0.133:19422".parse().unwrap()),
    ));
    let bytes = trace.serialize().unwrap();
    let serialized = std::str::from_utf8(&bytes).unwrap();
    for private in [
        local.to_string(),
        "incoming.relay.invalid".into(),
        "127.0.0.133".into(),
    ] {
        assert!(!serialized.contains(&private));
    }
    let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report["schema_version"], 2);
    assert_eq!(report["dropped_events"], 0);
    let events = report["events"].as_array().unwrap();
    assert_eq!(events.len(), 4);
    assert!(events.iter().all(|event| event["peer"] == 0));
    assert_eq!(events[0]["path"]["kind"], "relay");
    assert_eq!(events[1]["stage"], "incoming_transport_failed");
    assert_eq!(events[0]["operation"], events[1]["operation"]);
    assert_eq!(events[2]["path"]["kind"], "direct");
    assert_eq!(events[3]["stage"], "incoming_cancelled");
    assert_eq!(events[2]["operation"], events[3]["operation"]);
}

fn isolated_incoming_failure(
    buffer: &Buffer,
    local: EndpointId,
    first_operation: u64,
) -> Option<u64> {
    let local_ordinal = *buffer.endpoints.get(&local)?;
    let mut starts = buffer.events.iter().filter(|event| {
        event.local == local_ordinal
            && event.operation >= first_operation
            && matches!(event.stage, Stage::IncomingStarted { .. })
    });
    let started = starts.next()?;
    if starts.next().is_some() {
        return None;
    }
    buffer
        .events
        .iter()
        .any(|event| {
            event.local == local_ordinal
                && event.operation == started.operation
                && matches!(
                    event.stage,
                    Stage::IncomingTransportFailed {
                        reason: "local-transport-error"
                    }
                )
        })
        .then_some(started.operation)
}

#[test]
fn incoming_control_rejects_old_other_host_and_unrelated_failure_events() {
    let trace = Trace::new(Instant::now());
    let host = iroh::SecretKey::generate().public();
    let other = iroh::SecretKey::generate().public();
    let address = TransportAddr::Ip("127.0.0.1:19422".parse().unwrap());
    IncomingHandshake::begin(trace.incoming_operation(host), &address)
        .failed("local-transport-error");
    let first_operation = trace.next_operation.load(Ordering::SeqCst);
    IncomingHandshake::begin(trace.incoming_operation(other), &address)
        .failed("local-transport-error");
    assert!(
        isolated_incoming_failure(&trace.buffer.lock().unwrap(), host, first_operation).is_none()
    );
    let pending = IncomingHandshake::begin(trace.incoming_operation(host), &address);
    assert!(
        isolated_incoming_failure(&trace.buffer.lock().unwrap(), host, first_operation).is_none()
    );
    pending.failed("identity-handshake-error");
    assert!(
        isolated_incoming_failure(&trace.buffer.lock().unwrap(), host, first_operation).is_none()
    );
}

#[test]
#[ignore = "Explicit loopback room/Iroh tracing; synthetic profiles, no public network or audio devices"]
fn native_room_trace_observes_incoming_success_and_alpn_failure() -> anyhow::Result<()> {
    use crate::networking::{mode::EndpointMode, room};
    use anyhow::{Context, ensure};
    use std::time::Duration;

    fn quic_transport_error_code(error: &iroh::endpoint::ConnectError) -> Option<u64> {
        use iroh::endpoint::{ConnectError, ConnectingError, ConnectionError};
        let connection_error = match error {
            ConnectError::Connection { source, .. } => source,
            ConnectError::Connecting {
                source: ConnectingError::ConnectionError { source, .. },
                ..
            } => source,
            _ => return None,
        };
        match connection_error {
            ConnectionError::TransportError(error) => Some(error.code.into()),
            ConnectionError::ConnectionClosed(close) => Some(close.error_code.into()),
            _ => None,
        }
    }

    fn event_matching(
        handle: &room::RoomHandle,
        matches: impl Fn(&room::Event) -> bool,
    ) -> anyhow::Result<room::Event> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let event = handle
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
            if matches(&event) {
                return Ok(event);
            }
        }
    }

    crate::validate_ui_fixture_directory()?;
    let paths = DataPaths::initialize()?;
    let diagnostics = paths.settings.join("Diagnostics").canonicalize()?;
    let root = diagnostics.join(format!("incoming-trace-{}", room::random_id()));
    let settings = |role: &str| -> anyhow::Result<_> {
        let settings = root.join(role).join("DataCampfire/Settings");
        std::fs::create_dir_all(&settings)?;
        Ok(settings)
    };
    let recording = start(&paths, Instant::now())?
        .context("This native control requires CAMPFIRE_TEST_ROOM_RECONNECT=1")?;
    let mut rooms = Vec::new();
    let mut identities = Vec::new();
    let mut control_operation = None;
    let result = (|| -> anyhow::Result<()> {
        rooms.push(room::start_automatically_approved_fixture(
            settings("host")?,
            "Host".into(),
            None,
            true,
        ));
        let room::Event::Ready { invite, own_id } = event_matching(&rooms[0], |event| {
            matches!(event, room::Event::Ready { .. })
        })?
        else {
            unreachable!()
        };
        identities.push(own_id);
        rooms.push(room::start_automatically_approved_fixture(
            settings("guest")?,
            "Guest".into(),
            Some(invite.clone()),
            true,
        ));
        let room::Event::Ready { own_id, .. } = event_matching(&rooms[1], |event| {
            matches!(event, room::Event::Ready { .. })
        })?
        else {
            unreachable!()
        };
        identities.push(own_id);
        for room in &rooms {
            event_matching(
                room,
                |event| matches!(event, room::Event::Members(members) if members.len() == 2),
            )?;
        }
        // A fresh third host has no legitimate peer dials that could be
        // mistaken for the deliberately unsupported ALPN connection.
        rooms.push(room::start_automatically_approved_fixture(
            settings("alpn-host")?,
            "ALPN host".into(),
            None,
            true,
        ));
        let room::Event::Ready { invite, own_id } = event_matching(&rooms[2], |event| {
            matches!(event, room::Event::Ready { .. })
        })?
        else {
            unreachable!()
        };
        identities.push(own_id);
        let control_host = invite.host.id;
        let trace = active().context("Incoming collector is inactive")?;
        let first_operation = trace.next_operation.load(Ordering::SeqCst);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            let outsider = EndpointMode::Loopback.builder()?.bind().await?;
            identities.push(outsider.id().to_string());
            let connected = tokio::time::timeout(
                Duration::from_secs(4),
                outsider.connect(invite.host, b"campfire/unsupported-trace-control"),
            )
            .await;
            outsider.close().await;
            let error = connected
                .context("ALPN control connection timed out")?
                .err()
                .context("Unsupported ALPN unexpectedly connected")?;
            ensure!(
                quic_transport_error_code(&error) == Some(0x178),
                "ALPN control requires QUIC no_application_protocol (0x178)"
            );
            Ok::<_, anyhow::Error>(())
        })?;
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            control_operation = isolated_incoming_failure(
                &trace.buffer.lock().unwrap(),
                control_host,
                first_operation,
            );
            if control_operation.is_some() {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "Missing unique start/failure pair on the isolated ALPN host before shutdown"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    })();
    let mut shutdown = Ok(());
    for room in &rooms {
        if let Err(error) = room.stop_and_wait() {
            shutdown = Err(error);
        }
    }
    let exported = recording.finish();
    result?;
    shutdown?;
    exported?;
    let bytes = std::fs::read(diagnostics.join("room-reconnect.json"))?;
    let serialized = std::str::from_utf8(&bytes)?;
    for identity in identities {
        ensure!(
            !serialized.contains(&identity),
            "Identity leaked into trace"
        );
    }
    let report: serde_json::Value = serde_json::from_slice(&bytes)?;
    ensure!(report["dropped_events"] == 0);
    let events = report["events"]
        .as_array()
        .context("Missing trace events")?;
    let completed = events
        .iter()
        .filter(|event| event["stage"] == "incoming_transport_connected")
        .collect::<Vec<_>>();
    ensure!(
        !completed.is_empty(),
        "Runtime did not trace a ready incoming Iroh connection"
    );
    ensure!(
        events
            .iter()
            .any(|event| event["stage"] == "incoming_transport_failed"
                && event["operation"].as_u64() == control_operation),
        "Export lost the ALPN operation confirmed before shutdown"
    );
    for connected in &completed {
        let started = events
            .iter()
            .find(|event| {
                event["stage"] == "incoming_started" && event["operation"] == connected["operation"]
            })
            .context("Missing incoming start")?;
        ensure!(started["peer"] == 0 && connected["peer"].as_u64().unwrap_or(0) > 0);
    }
    ensure!(root.canonicalize()?.starts_with(&diagnostics));
    std::fs::remove_dir_all(root)?;
    println!(
        "Incoming runtime trace passed: ready Iroh connections={}, isolated ALPN 0x178 failure matched by operation before shutdown, identities redacted",
        completed.len()
    );
    Ok(())
}

#[test]
fn simultaneous_lookup_lifecycles_are_retained_below_the_event_limit() {
    let trace = Trace::new(Instant::now());
    let local = iroh::SecretKey::generate().public();
    let peer = iroh::SecretKey::generate().public();
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|threads| {
        for _ in 0..8 {
            let trace = &trace;
            let barrier = &barrier;
            threads.spawn(move || {
                barrier.wait();
                for _ in 0..200 {
                    Lookup::begin(trace.operation(local, peer), Resolver::Dns).finish(false);
                }
            });
        }
    });
    assert_eq!(trace.dropped.load(Ordering::Relaxed), 0);
    let buffer = trace.buffer.lock().unwrap();
    assert_eq!(buffer.events.len(), 3200);
    let mut operations = HashMap::<u64, usize>::new();
    for event in &buffer.events {
        *operations.entry(event.operation).or_default() += 1;
    }
    assert_eq!(operations.len(), 1600);
    assert!(operations.values().all(|count| *count == 2));
}

#[test]
fn a_full_reconnect_report_stays_bounded_and_counts_omitted_events() {
    let trace = Trace::new(Instant::now());
    let local = iroh::SecretKey::generate().public();
    let peer = iroh::SecretKey::generate().public();
    for _ in 0..MAX_EVENTS + 1 {
        trace.operation(local, peer).record(|_| Stage::LookupError);
    }
    assert_eq!(trace.buffer.lock().unwrap().events.len(), MAX_EVENTS);
    assert_eq!(trace.dropped.load(Ordering::Relaxed), 1);
}

#[test]
fn reconnect_report_correlates_old_and_new_relay_hints_without_addresses_or_keys() {
    let trace = Trace::new(Instant::now());
    let local = iroh::SecretKey::generate().public();
    let peer = iroh::SecretKey::generate().public();
    let old_relay = "https://old.relay.invalid./".parse::<RelayUrl>().unwrap();
    let new_relay = "https://new.relay.invalid./".parse::<RelayUrl>().unwrap();
    let old = EndpointAddr::new(peer)
        .with_relay_url(old_relay.clone())
        .with_ip_addr("127.0.0.133:19422".parse().unwrap());
    let new = EndpointAddr::new(peer).with_relay_url(new_relay.clone());

    let dial = Dial::begin(trace.operation(local, peer), &old);
    let lookup = Lookup::begin(trace.operation(local, peer), Resolver::Dns);
    lookup.result(&new);
    lookup.finish(false);
    dial.operation
        .record(|buffer| Stage::DialTransportConnected {
            path: buffer.path(Some(&TransportAddr::Relay(new_relay))),
        });
    dial.finish("ActorAcceptance".into(), "completed");
    Lookup::begin(trace.operation(local, peer), Resolver::Pkarr).finish(true);
    drop(Lookup::begin(trace.operation(local, peer), Resolver::Dns));
    drop(Dial::begin(trace.operation(local, peer), &old));

    let bytes = trace.serialize().unwrap();
    let serialized = std::str::from_utf8(&bytes).unwrap();
    for private in [
        local.to_string(),
        peer.to_string(),
        old_relay.to_string(),
        "new.relay.invalid".into(),
        "127.0.0.133".into(),
    ] {
        assert!(!serialized.contains(&private), "{serialized}");
    }
    let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report["dropped_events"], 0);
    let events = report["events"].as_array().unwrap();
    assert_eq!(events[0]["relay_hints"], serde_json::json!([1]));
    assert_eq!(events[2]["relay_hints"], serde_json::json!([2]));
    assert_eq!(events[4]["path"]["ordinal"], 2);
    assert_eq!(events[0]["operation"], events[5]["operation"]);
    assert_eq!(events[1]["operation"], events[3]["operation"]);
    assert_eq!(events[7]["stage"], "lookup_timed_out");
    assert_eq!(events[9]["stage"], "lookup_cancelled");
    assert_eq!(events[11]["stage"], "dial_cancelled");
    assert!(
        events
            .iter()
            .all(|event| event["local"] == 1 && event["peer"] == 2)
    );
}
