use crate::call_states::{
    CallOutcome, CallPhase, CallSignal, CallTarget, CancelledIncomingCalls, OutgoingCalls,
};
use std::time::{Duration, Instant};

#[test]
fn answer_after_deadline_is_expired_even_before_timer_poll() {
    let target = CallTarget::Contact("friend".into());
    let mut calls = OutgoingCalls::default();
    let start = Instant::now();
    calls.start(
        target.clone(),
        "Friend".into(),
        "id".into(),
        start,
        Some(true),
    );
    calls.answer(
        &target,
        Some(&CallSignal {
            call_id: "id".into(),
            outcome: CallOutcome::Accepted,
        }),
        true,
        || start + Duration::from_secs(31),
    );
    assert_eq!(calls.get(&target).unwrap().phase, CallPhase::Expired);
    assert_eq!(
        calls.delivered(&target, "id", true).unwrap().outcome,
        CallOutcome::Expired
    );
}
#[test]
fn stale_answers_and_late_delivery_cannot_revive_an_old_invitation() {
    let target = CallTarget::Contact("friend".into());
    let start = Instant::now();
    let mut calls = OutgoingCalls::default();
    assert!(calls.start(target.clone(), "Friend".into(), "first".into(), start, None));
    assert!(!calls.start(
        target.clone(),
        "Friend".into(),
        "duplicate".into(),
        start,
        None
    ));
    calls.cancel(&target);
    assert_eq!(
        calls.delivered(&target, "first", true).unwrap().outcome,
        CallOutcome::Cancelled
    );
    assert!(calls.start(
        target.clone(),
        "Friend".into(),
        "second".into(),
        start,
        None
    ));
    calls.answer(
        &target,
        Some(&CallSignal {
            call_id: "first".into(),
            outcome: CallOutcome::Accepted,
        }),
        true,
        || start,
    );
    assert_eq!(calls.get(&target).unwrap().phase, CallPhase::Preparing);
    calls.answer(
        &target,
        Some(&CallSignal {
            call_id: "second".into(),
            outcome: CallOutcome::Busy,
        }),
        false,
        || start,
    );
    calls.delivered(&target, "second", true);
    assert_eq!(calls.get(&target).unwrap().phase, CallPhase::Busy);
    calls.start(
        target.clone(),
        "Friend".into(),
        "third".into(),
        start,
        Some(true),
    );
    assert_eq!(
        calls.expire(start + Duration::from_secs(30))[0].1.outcome,
        CallOutcome::Expired
    );
    calls.answer(
        &target,
        Some(&CallSignal {
            call_id: "third".into(),
            outcome: CallOutcome::Accepted,
        }),
        true,
        || start,
    );
    assert_eq!(calls.get(&target).unwrap().phase, CallPhase::Expired);
}
#[test]
fn cancellation_before_request_is_bounded_and_eventually_expires() {
    let target = CallTarget::RoomPeer("peer".into());
    let start = Instant::now();
    let mut cancelled = CancelledIncomingCalls::default();
    for index in 0..40 {
        cancelled.remember(target.clone(), index.to_string(), start);
    }
    assert!(!cancelled.contains(&target, "0", start));
    assert!(cancelled.contains(&target, "39", start));
    assert!(!cancelled.contains(&target, "39", start + Duration::from_secs(60)));
}

#[test]
fn clearing_invitations_only_signals_active_structured_peers() {
    let start = Instant::now();
    let structured = CallTarget::RoomPeer("structured".into());
    let ended = CallTarget::Contact("ended".into());
    let legacy = CallTarget::RoomPeer("legacy".into());
    let mut calls = OutgoingCalls::default();
    for (target, supports_signals) in [(&structured, true), (&ended, true), (&legacy, false)] {
        calls.start(
            target.clone(),
            "Friend".into(),
            "id".into(),
            start,
            Some(supports_signals),
        );
    }
    calls.answer(&ended, None, false, || start);
    calls.dismiss(&structured);
    assert!(calls.active(&structured));

    let signals: Vec<_> = calls.cancel_all().collect();
    assert!(calls.is_empty());
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0].0, structured);
    assert_eq!(signals[0].1.outcome, CallOutcome::Cancelled);
}
