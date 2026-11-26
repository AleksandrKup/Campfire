use campfire_domain::calls::{
    CallTarget,
    missed::{MissedCalls, MissedReason},
};
use serde_json::json;

#[test]
fn persistence_deduplicates_an_invitation_by_the_authenticated_target() {
    let first = CallTarget::Contact("first".into());
    let second = CallTarget::Contact("second".into());
    let mut calls = MissedCalls::default();
    assert!(calls.record(&first, Some("same-id"), "Тёзка", 1, MissedReason::Expired));
    assert!(!calls.record(
        &first,
        Some("same-id"),
        "Тёзка",
        2,
        MissedReason::CallerEnded
    ));
    assert!(calls.record(
        &second,
        Some("same-id"),
        "Тёзка",
        3,
        MissedReason::Disconnected
    ));
    let persisted = json!([
        {
            "target": {"contact": "second"},
            "call_id": "same-id",
            "name": "Тёзка",
            "timestamp": 3,
            "reason": "disconnected"
        },
        {
            "target": {"contact": "first"},
            "call_id": "same-id",
            "name": "Тёзка",
            "timestamp": 1,
            "reason": "expired"
        }
    ]);
    assert_eq!(serde_json::to_value(&calls).unwrap(), persisted);
    let restored: MissedCalls = serde_json::from_value(persisted).unwrap();
    assert!(restored.contains(&first, "same-id"));
    assert!(restored.contains(&second, "same-id"));
}

#[test]
fn keeps_only_the_latest_fifty_calls_including_legacy_calls() {
    let target = CallTarget::RoomPeer("peer".into());
    let mut calls = MissedCalls::default();
    for timestamp in 0..70 {
        assert!(calls.record(&target, None, "Друг", timestamp, MissedReason::Expired));
    }
    let persisted = serde_json::to_value(&calls).unwrap();
    let rows = persisted.as_array().unwrap();
    assert_eq!(rows.len(), 50);
    assert_eq!(rows.first().unwrap()["timestamp"], 69);
    assert_eq!(rows.last().unwrap()["timestamp"], 20);
    assert_eq!(rows[0]["target"], json!({"room_peer": "peer"}));
    assert!(rows[0].get("call_id").is_none());
}
