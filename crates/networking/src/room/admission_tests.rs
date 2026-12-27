use super::tests::event_matching;
use super::{Command, Event, Invite, Member, Presence, RoomHandle, RoomMessage, random_id};
use campfire_application::room::admission::AdmissionFailure;
use campfire_application::room::notice::{ConnectionCause, Notice, Operation};
use std::{path::PathBuf, time::Duration};

pub(super) fn directory(label: &str) -> PathBuf {
    let root =
        crate::storage::test_fixture_root().join(format!("admission-{label}-{}", random_id()));
    std::fs::create_dir_all(&root).unwrap();
    root
}

pub(super) fn ready(handle: &RoomHandle) -> (Invite, String) {
    let Event::Ready { invite, own_id } =
        event_matching(handle, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    (invite, own_id)
}

pub(super) fn approve(host: &RoomHandle, key: &str) {
    let Event::AdmissionRequested { id, member } = event_matching(host, |event| {
        matches!(event, Event::AdmissionRequested { .. })
    }) else {
        unreachable!()
    };
    assert_eq!(member.address.id.to_string(), key);
    host.commands
        .blocking_send(Command::AdmissionDecision { id, allow: true })
        .unwrap();
}

pub(super) fn members(handle: &RoomHandle, expected: usize) {
    members_with_timeout(handle, expected, Duration::from_secs(15));
}

pub(super) fn members_with_timeout(handle: &RoomHandle, expected: usize, timeout: Duration) {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match handle.events.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::Members(members)) if members.len() == expected => return,
            Ok(Event::AdmissionRequested { .. }) => {
                panic!("A previously approved identity asked again")
            }
            Ok(Event::Status(status)) => eprintln!("admission: {status:?}"),
            _ => {}
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Expected {expected} members"
        );
    }
}

pub(crate) fn automatic_invitation_waits_for_an_offline_participant_and_admits_without_owner() {
    use crate::mode::NetworkMode::LocalNetwork;
    let root = directory("automatic-offline-owner");
    let host_path = root.join("host/DataCampfire/Settings");
    let member_path = root.join("member/DataCampfire/Settings");
    let newcomer_path = root.join("new/DataCampfire/Settings");
    for path in [&host_path, &member_path, &newcomer_path] {
        std::fs::create_dir_all(path).unwrap();
    }
    let host = super::start(host_path, "Owner".into(), None, LocalNetwork);
    let (original, _) = ready(&host);
    let member = super::start(
        member_path.clone(),
        "Member".into(),
        Some(original),
        LocalNetwork,
    );
    let (_, member_key) = ready(&member);
    approve(&host, &member_key);
    members(&host, 2);
    members(&member, 2);
    host.commands
        .blocking_send(Command::CreateInvitation(
            super::InvitationLifetime::OneHour,
        ))
        .unwrap();
    let Event::InvitationUpdated(invite) = event_matching(
        &host,
        |event| matches!(event, Event::InvitationUpdated(invite) if invite.validity.automatic_admission && !invite.participant_routes.is_empty()),
    ) else {
        unreachable!()
    };
    let invite = Invite::parse(&invite.encode().unwrap()).unwrap();
    assert_eq!(invite.participant_routes[0].id.to_string(), member_key);
    host.stop_and_wait().unwrap();
    member.stop_and_wait().unwrap();
    let newcomer = super::start(
        newcomer_path,
        "Newcomer".into(),
        Some(invite.clone()),
        LocalNetwork,
    );
    ready(&newcomer);
    let member = super::start(member_path, "Member".into(), Some(invite), LocalNetwork);
    assert_eq!(ready(&member).1, member_key);
    members(&member, 2);
    members(&newcomer, 2);
}

pub(crate) fn approval_is_required_for_a_new_key_and_survives_host_and_guest_restart() {
    let root = directory("restart");
    let host_settings = root.join("host");
    let guest_settings = root.join("guest");
    let stranger_settings = root.join("stranger");
    for path in [&host_settings, &guest_settings, &stranger_settings] {
        std::fs::create_dir_all(path).unwrap();
    }
    let host = super::start(host_settings.clone(), "Host".into(), None, true);
    let (invite, _) = ready(&host);
    assert_eq!(invite.version, 2);
    assert_eq!(Invite::parse(&invite.encode().unwrap()).unwrap().version, 2);
    let guest = super::start(
        guest_settings.clone(),
        "Same name".into(),
        Some(invite.clone()),
        true,
    );
    let (_, guest_key) = ready(&guest);
    approve(&host, &guest_key);
    members(&host, 2);
    members(&guest, 2);
    drop(guest);
    members(&host, 1);
    drop(host);
    let host = super::start(host_settings, "Renamed host".into(), Some(invite), true);
    let (invite, _) = ready(&host);
    let guest = super::start(
        guest_settings,
        "Renamed guest".into(),
        Some(invite.clone()),
        true,
    );
    assert_eq!(ready(&guest).1, guest_key);
    members(&host, 2);
    members(&guest, 2);
    let stranger = super::start(
        stranger_settings,
        "Renamed guest".into(),
        Some(invite),
        true,
    );
    let (_, stranger_key) = ready(&stranger);
    assert_ne!(guest_key, stranger_key);
    let Event::AdmissionRequested { id, member } = event_matching(&host, |event| {
        matches!(event, Event::AdmissionRequested { .. })
    }) else {
        unreachable!()
    };
    assert_eq!(member.address.id.to_string(), stranger_key);
    host.commands
        .blocking_send(Command::AdmissionDecision { id, allow: false })
        .unwrap();
    event_matching(&stranger, |event| {
        matches!(
            event,
            Event::Status(Notice::Connection(
                Operation::Dial,
                ConnectionCause::Admission(AdmissionFailure::Rejected)
            ))
        )
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        let event = host.events.recv_timeout(Duration::from_millis(50));
        assert!(
            !matches!(event, Ok(Event::AdmissionRequested { .. })),
            "A denied request must not repeat automatically"
        );
        if let Ok(Event::Members(roster)) = event {
            assert!(
                !roster
                    .iter()
                    .any(|member| member.address.id.to_string() == stranger_key)
            );
        }
    }
}

pub(crate) fn closing_before_approval_releases_the_request_for_the_same_key() {
    let root = directory("cancel");
    let host_directory = root.join("host");
    let guest_directory = root.join("guest");
    for path in [&host_directory, &guest_directory] {
        std::fs::create_dir_all(path).unwrap();
    }
    let host = super::start(host_directory, "Host".into(), None, true);
    let (invite, _) = ready(&host);
    let guest = super::start(
        guest_directory.clone(),
        "Guest".into(),
        Some(invite.clone()),
        true,
    );
    let (_, guest_key) = ready(&guest);
    let Event::AdmissionRequested { id, member } = event_matching(&host, |event| {
        matches!(event, Event::AdmissionRequested { .. })
    }) else {
        unreachable!()
    };
    assert_eq!(member.address.id.to_string(), guest_key);
    drop(guest);
    event_matching(
        &host,
        |event| matches!(event, Event::AdmissionFinished(request_id) if request_id == &id),
    );
    let rejoined = super::start(guest_directory, "Guest".into(), Some(invite), true);
    assert_eq!(ready(&rejoined).1, guest_key);
    approve(&host, &guest_key);
    members(&host, 2);
    members(&rejoined, 2);
}

pub(crate) fn signed_admission_forms_a_mesh_and_cannot_be_bypassed_via_a_neighbor() {
    let root = directory("mesh");
    let host_directory = root.join("host");
    let first_directory = root.join("first");
    let second_directory = root.join("second");
    for path in [&host_directory, &first_directory, &second_directory] {
        std::fs::create_dir_all(path).unwrap();
    }
    let host = super::start(host_directory, "Host".into(), None, true);
    let (invite, _) = ready(&host);
    let first = super::start(
        first_directory.clone(),
        "First".into(),
        Some(invite.clone()),
        true,
    );
    let (_, first_key) = ready(&first);
    approve(&host, &first_key);
    members(&first, 2);
    let second = super::start(
        second_directory,
        "Second".into(),
        Some(invite.clone()),
        true,
    );
    let (_, second_key) = ready(&second);
    approve(&host, &second_key);
    members(&host, 3);
    let Event::Members(roster) = event_matching(
        &first,
        |event| matches!(event, Event::Members(roster) if roster.len() == 3),
    ) else {
        unreachable!()
    };
    members(&second, 3);
    let first_address = roster
        .into_iter()
        .find(|member| member.address.id.to_string() == first_key)
        .unwrap()
        .address;
    let bytes = std::fs::read(
        first_directory
            .join("RoomAdmission")
            .join(format!("{}.permit.json", invite.room_id())),
    )
    .unwrap();
    let copied_permit = serde_json::from_slice(&bytes).unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let attacker = super::loopback_endpoint_builder()
            .unwrap()
            .bind()
            .await
            .unwrap();
        // No downgrade: a v2 room never accepts the old ALPN.
        for old_protocol in [b"campfire/room/4", b"campfire/room/8", b"campfire/room/9"] {
            assert!(
                attacker
                    .connect(first_address.clone(), old_protocol.as_slice())
                    .await
                    .is_err()
            );
        }
        for permit in [None, Some(copied_permit)] {
            let connection = attacker
                .connect(first_address.clone(), super::ALPN)
                .await
                .unwrap();
            let (mut send_stream, mut receive_stream) = connection.open_bi().await.unwrap();
            super::protocol::write_wire(
                &mut send_stream,
                &RoomMessage::SecureHello {
                    chat_stream: false,
                    admission_delegations: Vec::new(),
                    access_decisions: Vec::new(),
                    invitation: Box::new(invite.clone()),
                    member: Box::new(Member {
                        structured_calls: true,
                        name: "First".into(),
                        address: attacker.addr(),
                        presence: Presence::default(),
                        contact: None,
                    }),
                    permit,
                    grant: None,
                },
            )
            .await
            .unwrap();
            assert!(matches!(
                tokio::time::timeout(
                    Duration::from_secs(3),
                    super::protocol::read_wire(&mut receive_stream)
                )
                .await
                .unwrap(),
                Ok(RoomMessage::AdmissionRejected { .. })
            ));
        }
        attacker.close().await;
    });
    drop(host);
    // Admitted neighbors keep their direct chat after the creator leaves.
    first
        .commands
        .blocking_send(Command::Text {
            id: crate::identifiers::random_id(),
            channel: crate::chat::channels::TextChannel::General,
            text: "signed mesh still works".into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    event_matching(
        &second,
        |event| matches!(event, Event::Message(message) if message.text == "signed mesh still works"),
    );
}
