use super::*;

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
