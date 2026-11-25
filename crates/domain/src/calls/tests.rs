use crate::{
    call_states::{
        CallOutcome, CallPhase, CallSignal, CallTarget, CancelledIncomingCalls, EndReason,
        IncomingCall, IncomingDecision, InvitationState, OutgoingCalls,
    },
    voice_channels::VoiceChannel,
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

#[test]
fn incoming_call_checks_joined_channel_then_duplicate_then_availability() {
    let room_call = IncomingCall {
        channel: VoiceChannel::General,
        same_room: true,
        private_call: false,
    };
    assert_eq!(
        room_call.decide(Some(VoiceChannel::General), || panic!("already joined")),
        IncomingDecision::Accept
    );
    assert_eq!(
        room_call.decide(Some(VoiceChannel::Games), || InvitationState::Duplicate),
        IncomingDecision::IgnoreDuplicate
    );
    assert_eq!(
        room_call.decide(Some(VoiceChannel::Games), || InvitationState::Idle),
        IncomingDecision::Busy
    );
    assert_eq!(
        room_call.decide(None, || InvitationState::Idle),
        IncomingDecision::Open {
            replaces_voice: false,
        }
    );

    let private_call = IncomingCall {
        same_room: false,
        private_call: true,
        ..room_call
    };
    assert_eq!(
        private_call.decide(Some(VoiceChannel::General), || InvitationState::Busy),
        IncomingDecision::Busy
    );
    assert_eq!(
        private_call.decide(Some(VoiceChannel::General), || InvitationState::Idle),
        IncomingDecision::Open {
            replaces_voice: true,
        }
    );
}

#[test]
fn private_call_waits_for_any_active_or_accepted_invitation() {
    use CallOutcome::{Accepted, Busy, Declined, Expired, Ringing};

    let scenarios: &[(&[Option<CallOutcome>], Option<EndReason>)] = &[
        (&[], None),
        (&[None, Some(Expired)], None),
        (&[Some(Ringing), Some(Expired)], None),
        (&[Some(Accepted), Some(Expired)], None),
        (&[Some(Declined), Some(Declined)], Some(EndReason::Declined)),
        (&[Some(Declined), Some(Busy)], Some(EndReason::Unavailable)),
        (
            &[Some(Declined), Some(Busy), Some(Expired)],
            Some(EndReason::TimedOut),
        ),
    ];
    let now = Instant::now();
    for &(outcomes, expected) in scenarios {
        let mut calls = OutgoingCalls::default();
        for (index, outcome) in outcomes.iter().enumerate() {
            let target = CallTarget::Contact(index.to_string());
            assert!(calls.start(target.clone(), "Friend".into(), "id".into(), now, None));
            if let Some(outcome) = outcome {
                let signal = CallSignal {
                    call_id: "id".into(),
                    outcome: *outcome,
                };
                calls.answer(&target, Some(&signal), false, || now);
            }
        }
        assert_eq!(calls.private_call_end_reason(), expected, "{outcomes:?}");
    }
}
