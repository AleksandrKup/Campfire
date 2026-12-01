use super::admission_tests::{directory, members, ready};
use super::tests::event_matching;
use super::{Command, Event, InvitationLifetime, Invite, Notice, Operation, timestamp};
use campfire_application::room::admission::AdmissionFailure;
use campfire_application::room::notice::ConnectionCause;
use std::time::{Duration, Instant};

pub(crate) fn expiration_blocks_new_keys_renewal_reaches_peers_and_approved_keys_can_return() {
    let root = directory("invitation-expiration");
    let host_directory = root.join("host");
    let guest_directory = root.join("guest");
    for path in [&host_directory, &guest_directory] {
        std::fs::create_dir_all(path).unwrap();
    }
    let host_key = iroh::SecretKey::generate();
    std::fs::write(host_directory.join("identity.key"), host_key.to_bytes()).unwrap();
    let mut expired = Invite::create(host_key.public().into(), "a".repeat(43), &host_key).unwrap();
    expired
        .renew_at(&host_key, InvitationLifetime::OneHour, timestamp() - 3601)
        .unwrap();
    let host = super::start(host_directory, "Host".into(), Some(expired), true);
    let (expired, _) = ready(&host);
    let room_id = expired.room_id();
    let rejected = super::start(
        guest_directory.clone(),
        "Guest".into(),
        Some(expired.clone()),
        true,
    );
    ready(&rejected);
    event_matching(&rejected, |event| {
        matches!(
            event,
            Event::Status(Notice::Connection(
                Operation::Dial,
                ConnectionCause::Admission(AdmissionFailure::InvitationExpired)
            ))
        )
    });
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        match host.events.recv_timeout(Duration::from_millis(50)) {
            Ok(Event::AdmissionRequested { .. }) => {
                panic!("An expired invite reached the approval queue")
            }
            Ok(Event::Members(roster)) => assert_eq!(roster.len(), 1),
            _ => {}
        }
    }
    drop(rejected);
    host.commands
        .blocking_send(Command::CreateInvitation(InvitationLifetime::OneHour))
        .unwrap();
    let Event::InvitationUpdated(renewed) =
        event_matching(&host, |event| matches!(event, Event::InvitationUpdated(_)))
    else {
        unreachable!()
    };
    assert_eq!(renewed.room_id(), room_id);
    assert_eq!(
        renewed.validity.expires_at - renewed.validity.issued_at,
        3600
    );
    renewed.ensure_unexpired_at(timestamp()).unwrap();
    let guest = super::start(guest_directory.clone(), "Guest".into(), Some(renewed), true);
    let (_, guest_key) = ready(&guest);
    members(&host, 2);
    members(&guest, 2);
    host.commands
        .blocking_send(Command::CreateInvitation(InvitationLifetime::OneDay))
        .unwrap();
    let Event::InvitationUpdated(received) = event_matching(
        &guest,
        |event| matches!(event, Event::InvitationUpdated(invite) if invite.validity.expires_at - invite.validity.issued_at == 86400),
    ) else {
        unreachable!()
    };
    assert_eq!(received.room_id(), room_id);
    guest
        .commands
        .blocking_send(Command::CreateInvitation(InvitationLifetime::OneHour))
        .unwrap();
    event_matching(&guest, |event| {
        matches!(
            event,
            Event::Status(Notice::Admission(AdmissionFailure::InvitationCreatorOnly))
        )
    });
    drop(guest);
    members(&host, 1);
    let returning = super::start(guest_directory, "Renamed guest".into(), Some(expired), true);
    assert_eq!(ready(&returning).1, guest_key);
    members(&host, 2);
    members(&returning, 2);
}
