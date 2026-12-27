use super::admission_tests::{approve, members, ready};
pub(crate) mod background_failures;
mod confirmation;
pub(crate) use confirmation::*;
mod partition;
pub(crate) use partition::*;
#[cfg(windows)]
pub(crate) mod process_restart;
pub(crate) mod rebind_control;
pub(crate) mod return_destinations;
pub(crate) mod return_transmits;
pub(crate) mod reverse_tuple;
pub(crate) mod strict_udp;
use super::fixture_activity::{FixtureSnapshot, SocketActivity};
use super::tests::event_matching;
use super::{Command, Event, Invite, RoomHandle};
use crate::mode::NetworkMode;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = crate::storage::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .join(format!("room-recovery-{}", super::random_id()));
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }
    fn settings(&self, name: &str) -> PathBuf {
        let path = self.root.join(name).join("DataCampfire/Settings");
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let allowed = crate::storage::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .canonicalize()
            .unwrap();
        let root = self.root.canonicalize().unwrap();
        assert!(root != allowed && root.starts_with(&allowed));
        let _ = std::fs::remove_dir_all(root);
    }
}
fn connect(path: &Path, name: &str, invitation: Option<Invite>) -> RoomHandle {
    super::start(
        path.to_path_buf(),
        name.into(),
        invitation,
        NetworkMode::LocalNetwork,
    )
}
fn stop(handle: RoomHandle) {
    handle.stop_and_wait().unwrap();
    drop(handle);
}
fn message(sender: &RoomHandle, receiver: &RoomHandle, text: &str) {
    sender
        .commands
        .blocking_send(Command::Text {
            id: crate::identifiers::random_id(),
            channel: crate::chat::channels::TextChannel::General,
            text: text.into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    event_matching(
        receiver,
        |event| matches!(event, Event::Message(message) if message.text == text),
    );
}

pub(crate) fn a_creator_with_a_new_port_recovers_an_admitted_member_on_their_saved_route() {
    use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};

    let fixture = Fixture::new();
    let host_path = fixture.settings("host");
    let guest_path = fixture.settings("guest");
    let host = connect(&host_path, "Host", None);
    let (old_invite, host_id) = ready(&host);
    let guest = connect(&guest_path, "Guest", Some(old_invite.clone()));
    let (_, guest_id) = ready(&guest);
    approve(&host, &guest_id);
    members(&host, 2);
    members(&guest, 2);
    message(&guest, &host, "До смены маршрута");
    stop(host);
    members(&guest, 1);

    let ports_path = host_path.join("room-ports.json");
    let ports: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&ports_path).unwrap()).unwrap();
    let ipv4_port = ports["ipv4_port"].as_u64().unwrap() as u16;
    let _old_ipv4 = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, ipv4_port)).unwrap();
    let _old_ipv6 = ports["ipv6_port"]
        .as_u64()
        .map(|port| UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port as u16)).unwrap());
    std::fs::remove_file(ports_path).unwrap();

    let host = connect(&host_path, "Host on a new route", Some(old_invite.clone()));
    let (new_invite, recovered_host_id) = ready(&host);
    assert_eq!(recovered_host_id, host_id);
    assert_eq!(new_invite.room_id(), old_invite.room_id());
    assert_eq!(new_invite.validity, old_invite.validity);
    assert!(
        new_invite
            .host
            .ip_addrs()
            .all(|address| !old_invite.host.ip_addrs().any(|old| old == address))
    );
    members(&host, 2);
    let Event::InvitationUpdated(fresh) = event_matching(
        &guest,
        |event| matches!(event, Event::InvitationUpdated(invite) if invite.host == new_invite.host),
    ) else {
        unreachable!()
    };
    assert_eq!(fresh.validity, old_invite.validity);
    members(&guest, 2);
    message(&host, &guest, "После смены маршрута создателя");
    message(&guest, &host, "Ответ с тем же допущенным ключом");
    stop(host);
    stop(guest);
}

pub(crate) fn admitted_peers_recover_after_individual_and_simultaneous_restarts_without_the_creator()
 {
    let fixture = Fixture::new();
    let host_path = fixture.settings("host");
    let first_path = fixture.settings("first");
    let second_path = fixture.settings("second");
    let mut identities = [iroh::SecretKey::generate(), iroh::SecretKey::generate()];
    identities.sort_by_key(|identity| identity.public().to_string());
    // Assign the keys explicitly to exercise recovery in both peer roles.
    std::fs::write(first_path.join("identity.key"), identities[0].to_bytes()).unwrap();
    std::fs::write(second_path.join("identity.key"), identities[1].to_bytes()).unwrap();
    let host = connect(&host_path, "Host", None);
    let (invite, _) = ready(&host);
    let first = connect(&first_path, "First", Some(invite.clone()));
    let (_, first_id) = ready(&first);
    approve(&host, &first_id);
    members(&first, 2);
    let second = connect(&second_path, "Second", Some(invite.clone()));
    let (_, second_id) = ready(&second);
    approve(&host, &second_id);
    for handle in [&host, &first, &second] {
        members(handle, 3);
    }
    stop(host);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    stop(first);
    members(&second, 1);
    let first = connect(&first_path, "First restarted", Some(invite.clone()));
    assert_eq!(ready(&first).1, first_id);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    message(&first, &second, "После возврата младшего ключа");
    message(&second, &first, "Ответ без создателя");
    stop(first);
    stop(second);
    // Both saved keys and ports return while the creator remains stopped.
    let first = connect(&first_path, "First cold", Some(invite.clone()));
    let second = connect(&second_path, "Second cold", Some(invite.clone()));
    assert_eq!(ready(&first).1, first_id);
    assert_eq!(ready(&second).1, second_id);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    message(&first, &second, "Оба перезапущены");
    let packet = campfire_audio::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            campfire_audio::voice_codec::VoiceHeader {
                session: 500,
                sequence: 0,
            },
            &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    super::tests::join_fixture_voice(&[&first, &second]);
    first.audio.blocking_send(packet.clone()).unwrap();
    let (author, received) = second
        .audio_events
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(author, first_id);
    assert_eq!(received, packet);
    // In-app room switching drops the old handle without waiting for its
    // QUIC shutdown. The saved port must be reused after that short release.
    drop(first);
    let first = connect(
        &first_path,
        "First immediate replacement",
        Some(invite.clone()),
    );
    assert_eq!(ready(&first).1, first_id);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    message(&first, &second, "После немедленной замены RoomHandle");
    let stranger_path = fixture.settings("stranger");
    std::fs::create_dir_all(stranger_path.join("RoomAdmission")).unwrap();
    let permit_name = format!("{}.permit.json", invite.room_id());
    std::fs::copy(
        first_path.join("RoomAdmission").join(&permit_name),
        stranger_path.join("RoomAdmission").join(&permit_name),
    )
    .unwrap();
    let cache_name = format!("{}.json", invite.room_id());
    std::fs::create_dir_all(stranger_path.join("RoomPeers")).unwrap();
    std::fs::copy(
        first_path.join("RoomPeers").join(&cache_name),
        stranger_path.join("RoomPeers").join(&cache_name),
    )
    .unwrap();
    let stranger = connect(
        &stranger_path,
        "Stranger with copied addresses",
        Some(invite),
    );
    ready(&stranger);
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    while std::time::Instant::now() < deadline {
        while let Ok(event) = stranger.events.try_recv() {
            if let Event::Members(members) = event {
                assert_eq!(members.len(), 1);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    stop(stranger);
    stop(first);
    stop(second);
}

pub(crate) fn orphaned_room_connects_guests_discovered_through_a_common_member() {
    let fixture = Fixture::new();
    let lower_path = fixture.settings("lower-guest");
    let common_path = fixture.settings("common-member");
    let newcomer_path = fixture.settings("newcomer");
    let mut identities = [
        iroh::SecretKey::generate(),
        iroh::SecretKey::generate(),
        iroh::SecretKey::generate(),
    ];
    identities.sort_by_key(iroh::SecretKey::public);
    for (path, identity) in [
        (&lower_path, &identities[0]),
        (&common_path, &identities[1]),
        (&newcomer_path, &identities[2]),
    ] {
        std::fs::write(path.join("identity.key"), identity.to_bytes()).unwrap();
    }
    let host = connect(&fixture.settings("host"), "Creator", None);
    let (invitation, _) = ready(&host);
    let lower = connect(&lower_path, "Lower guest", Some(invitation.clone()));
    let (_, lower_id) = ready(&lower);
    approve(&host, &lower_id);
    members(&host, 2);
    members(&lower, 2);
    let common = connect(&common_path, "Common member", Some(invitation));
    let (_, common_id) = ready(&common);
    approve(&host, &common_id);
    for participant in [&host, &lower, &common] {
        members(participant, 3);
    }
    host.commands
        .blocking_send(Command::CreateInvitation(
            super::InvitationLifetime::OneHour,
        ))
        .unwrap();
    let Event::InvitationUpdated(mut invitation) = event_matching(&host, |event| {
        matches!(event, Event::InvitationUpdated(updated)
            if updated.validity.automatic_admission
                && updated.participant_routes.iter().any(|route| route.id.to_string() == common_id))
    }) else {
        unreachable!()
    };
    invitation
        .participant_routes
        .retain(|route| route.id.to_string() == common_id);
    invitation.validate().unwrap();
    stop(host);
    for participant in [&lower, &common] {
        members(participant, 2);
    }

    // The newcomer knows only the common member, while the lower guest has
    // never seen the newcomer's identity or address.
    let newcomer = connect(&newcomer_path, "Newcomer", Some(invitation));
    let (completed, blocked) = std::sync::mpsc::channel();
    newcomer
        .commands
        .blocking_send(Command::BlockFixtureDial {
            peer: identities[0].public(),
            completed,
        })
        .unwrap();
    blocked.recv_timeout(Duration::from_secs(5)).unwrap();
    let (_, newcomer_id) = ready(&newcomer);
    for participant in [&lower, &common, &newcomer] {
        super::admission_tests::members_with_timeout(participant, 3, Duration::from_secs(35));
    }
    message(&lower, &newcomer, "Найден без создателя");
    message(&newcomer, &lower, "Новый участник на связи");
    super::tests::join_fixture_voice(&[&lower, &common, &newcomer]);
    let packet = campfire_audio::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            campfire_audio::voice_codec::VoiceHeader {
                session: 503,
                sequence: 0,
            },
            &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    for (speaker, listener, expected_author) in [
        (&lower, &newcomer, &lower_id),
        (&newcomer, &lower, &newcomer_id),
    ] {
        speaker.audio.blocking_send(packet.clone()).unwrap();
        let (author, received) = listener
            .audio_events
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(&author, expected_author);
        assert_eq!(received, packet);
    }
    stop(newcomer);
    stop(common);
    stop(lower);
}

pub(crate) fn lower_key_guest_can_dial_the_other_guest_while_both_see_the_creator() {
    let fixture = Fixture::new();
    let lower_path = fixture.settings("lower");
    let higher_path = fixture.settings("higher");
    let mut identities = [iroh::SecretKey::generate(), iroh::SecretKey::generate()];
    identities.sort_by_key(|identity| identity.public().to_string());
    std::fs::write(lower_path.join("identity.key"), identities[0].to_bytes()).unwrap();
    std::fs::write(higher_path.join("identity.key"), identities[1].to_bytes()).unwrap();

    let creator = connect(&fixture.settings("creator"), "Creator", None);
    let (invitation, _) = ready(&creator);
    let higher = connect(&higher_path, "Higher", Some(invitation.clone()));
    let (_, higher_id) = ready(&higher);
    approve(&creator, &higher_id);
    members(&creator, 2);
    members(&higher, 2);

    // Model a NAT/firewall that allows the lower guest to initiate a link
    // but does not let the higher guest open one in the other direction.
    let (completed, result) = std::sync::mpsc::channel();
    higher
        .commands
        .blocking_send(Command::BlockFixtureDial {
            peer: identities[0].public(),
            completed,
        })
        .unwrap();
    result.recv_timeout(Duration::from_secs(5)).unwrap();
    let lower = connect(&lower_path, "Lower", Some(invitation));
    let (_, lower_id) = ready(&lower);
    approve(&creator, &lower_id);
    for participant in [&creator, &higher, &lower] {
        super::admission_tests::members_with_timeout(participant, 3, Duration::from_secs(35));
    }
    message(&lower, &higher, "Lower guest reached the higher guest");
    message(&higher, &lower, "The direct link works in both directions");
    stop(lower);
    stop(higher);
    stop(creator);
}

pub(crate) fn three_clients_recover_after_a_temporary_admission_refusal_without_restart() {
    three_clients_recover_after_admission_failure(
        campfire_application::room::admission::AdmissionFailure::AwaitingApproval,
    );
}

pub(crate) fn three_clients_retry_after_expired_admission_without_restart() {
    three_clients_recover_after_admission_failure(
        campfire_application::room::admission::AdmissionFailure::InvitationExpired,
    );
}

fn three_clients_recover_after_admission_failure(
    failure: campfire_application::room::admission::AdmissionFailure,
) {
    let fixture = Fixture::new();
    let existing_path = fixture.settings("existing");
    let newcomer_path = fixture.settings("newcomer");
    let mut identities = [iroh::SecretKey::generate(), iroh::SecretKey::generate()];
    identities.sort_by_key(|identity| identity.public().to_string());
    std::fs::write(existing_path.join("identity.key"), identities[0].to_bytes()).unwrap();
    std::fs::write(newcomer_path.join("identity.key"), identities[1].to_bytes()).unwrap();

    let creator = connect(&fixture.settings("creator"), "Creator", None);
    let (invitation, _) = ready(&creator);
    let existing = connect(&existing_path, "Existing", Some(invitation.clone()));
    let (_, existing_id) = ready(&existing);
    approve(&creator, &existing_id);
    members(&creator, 2);
    members(&existing, 2);

    let newcomer_key = identities[1].public();
    let (completed, blocked) = std::sync::mpsc::channel();
    existing
        .commands
        .blocking_send(Command::BlockFixtureDial {
            peer: newcomer_key,
            completed,
        })
        .unwrap();
    blocked.recv_timeout(Duration::from_secs(5)).unwrap();
    let (armed, armed_result) = std::sync::mpsc::channel();
    let (observed, refused) = std::sync::mpsc::channel();
    existing
        .commands
        .blocking_send(Command::RetryFixtureAdmissionOnce {
            peer: newcomer_key,
            failure,
            armed,
            observed,
        })
        .unwrap();
    armed_result.recv_timeout(Duration::from_secs(5)).unwrap();

    let newcomer = connect(&newcomer_path, "Newcomer", Some(invitation));
    let (_, newcomer_id) = ready(&newcomer);
    approve(&creator, &newcomer_id);
    members(&creator, 3);
    refused
        .recv_timeout(Duration::from_secs(12))
        .expect("The first direct attempt must be refused");
    members(&existing, 3);
    members(&newcomer, 3);
    message(&newcomer, &existing, "Message after an automatic retry");
    message(&existing, &newcomer, "Reply on the recovered link");
    stop(newcomer);
    stop(existing);
    stop(creator);
}

pub(crate) fn a_new_guest_uses_the_creator_address_learned_through_a_common_member() {
    use std::net::{Ipv4Addr, UdpSocket};

    let fixture = Fixture::new();
    let creator = connect(&fixture.settings("creator"), "Creator", None);
    let (original, _) = ready(&creator);
    let common = connect(
        &fixture.settings("common"),
        "Common",
        Some(original.clone()),
    );
    let (_, common_id) = ready(&common);
    approve(&creator, &common_id);
    members(&creator, 2);
    members(&common, 2);
    creator
        .commands
        .blocking_send(Command::CreateInvitation(
            super::InvitationLifetime::OneHour,
        ))
        .unwrap();
    let Event::InvitationUpdated(mut invitation) = event_matching(&creator, |event| {
        matches!(event, Event::InvitationUpdated(updated)
            if updated.validity.automatic_admission
                && updated.participant_routes.iter().any(|route| route.id.to_string() == common_id))
    }) else {
        unreachable!()
    };
    // This key has never connected to the creator, so reverse recovery cannot
    // rely on an approved member or a previously authenticated route.
    let stale_creator = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    invitation.host = iroh::EndpointAddr::new(invitation.host.id)
        .with_ip_addr(stale_creator.local_addr().unwrap());
    let newcomer = connect(&fixture.settings("newcomer"), "Newcomer", Some(invitation));
    ready(&newcomer);
    members(&common, 3);
    for participant in [&creator, &newcomer] {
        super::admission_tests::members_with_timeout(participant, 3, Duration::from_secs(30));
    }
    message(
        &newcomer,
        &creator,
        "The fresh creator route carries a direct message",
    );
    message(&creator, &newcomer, "The new guest is directly connected");
    stop(newcomer);
    stop(common);
    stop(creator);
}

pub(crate) fn creator_recovers_a_returning_guest_through_their_common_member() {
    use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};

    let fixture = Fixture::new();
    let guest_path = fixture.settings("returning-guest");
    let creator = connect(&fixture.settings("creator"), "Creator", None);
    let (invitation, _) = ready(&creator);
    let common = connect(
        &fixture.settings("common"),
        "Common",
        Some(invitation.clone()),
    );
    let (_, common_id) = ready(&common);
    approve(&creator, &common_id);
    members(&creator, 2);

    let guest = connect(&guest_path, "Guest", Some(invitation));
    let (old_invitation, guest_id) = ready(&guest);
    approve(&creator, &guest_id);
    for participant in [&creator, &common, &guest] {
        members(participant, 3);
    }
    stop(guest);
    members(&creator, 2);
    members(&common, 2);

    // Both old directions are unavailable. The returning client can reach
    // the common member with its invitation, which carries a stale creator route.
    let ports_path = guest_path.join("room-ports.json");
    let ports: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&ports_path).unwrap()).unwrap();
    let old_ipv4_port = ports["ipv4_port"].as_u64().unwrap() as u16;
    let _old_guest_ipv4 = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, old_ipv4_port)).unwrap();
    let _old_guest_ipv6 = ports["ipv6_port"]
        .as_u64()
        .map(|port| UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port as u16)).unwrap());
    std::fs::remove_file(ports_path).unwrap();
    let stale_creator = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();

    creator
        .commands
        .blocking_send(Command::CreateInvitation(
            super::InvitationLifetime::OneHour,
        ))
        .unwrap();
    let Event::InvitationUpdated(mut invitation) = event_matching(&creator, |event| {
        matches!(event, Event::InvitationUpdated(updated)
            if updated.validity != old_invitation.validity
                && updated.validity.automatic_admission
                && updated.participant_routes.iter().any(|route| route.id.to_string() == common_id))
    }) else {
        unreachable!()
    };
    invitation.host = iroh::EndpointAddr::new(invitation.host.id)
        .with_ip_addr(stale_creator.local_addr().unwrap());
    let guest = connect(&guest_path, "Guest on a new port", Some(invitation));
    assert_eq!(ready(&guest).1, guest_id);
    members(&common, 3);
    super::admission_tests::members_with_timeout(&creator, 3, Duration::from_secs(30));
    members(&guest, 3);
    message(
        &creator,
        &guest,
        "Creator reached the returning guest directly",
    );
    message(
        &guest,
        &creator,
        "The recovered link carries replies directly",
    );

    stop(guest);
    stop(common);
    stop(creator);
}

pub(crate) fn surviving_mesh_recovers_one_dropped_edge_without_restarting_members() {
    let fixture = Fixture::new();
    let creator = connect(&fixture.settings("creator"), "Creator", None);
    let (invitation, _) = ready(&creator);
    let mut participants = Vec::new();
    let mut identities = Vec::new();
    for index in 0..3 {
        let participant = connect(
            &fixture.settings(&format!("participant-{index}")),
            &format!("Participant {index}"),
            Some(invitation.clone()),
        );
        let (_, identity) = ready(&participant);
        approve(&creator, &identity);
        participants.push(participant);
        identities.push(identity);
    }
    members(&creator, 4);
    for participant in &participants {
        members(participant, 4);
    }
    stop(creator);
    for participant in &participants {
        members(participant, 3);
        while participant.events.try_recv().is_ok() {}
    }
    super::tests::join_fixture_voice(&participants.iter().collect::<Vec<_>>());
    let (completed, result) = std::sync::mpsc::channel();
    participants[0]
        .commands
        .blocking_send(Command::DisconnectFixturePeer {
            peer: identities[1].clone(),
            completed,
        })
        .unwrap();
    assert!(result.recv_timeout(Duration::from_secs(5)).unwrap());
    // The same actor first reports the missing edge, then rediscovers it.
    // Existing handles and signed admission remain in use throughout.
    for participant in &participants[..2] {
        members(participant, 2);
        members(participant, 3);
    }
    message(
        &participants[0],
        &participants[1],
        "Переподключение ребра без создателя",
    );
    message(
        &participants[1],
        &participants[0],
        "Ответ после восстановления",
    );
    message(
        &participants[2],
        &participants[0],
        "Третий участник остался доступен",
    );
    // Voice membership survives reconnection; selecting an unchanged channel
    // emits no new roster, so retain the existing route and verify actual packets.
    let packet = campfire_audio::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            campfire_audio::voice_codec::VoiceHeader {
                session: 501,
                sequence: 0,
            },
            &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    for (sender, receiver) in [(0, 1), (1, 0)] {
        participants[sender]
            .audio
            .blocking_send(packet.clone())
            .unwrap();
        let (author, received) = participants[receiver]
            .audio_events
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(author, identities[sender]);
        assert_eq!(received, packet);
    }
    for participant in participants {
        stop(participant);
    }
}

pub(crate) fn resume_notifications_keep_the_live_room_and_voice_route() -> anyhow::Result<()> {
    let fixture = Fixture::new();
    let host = connect(&fixture.settings("resume-host"), "Host", None);
    let (invitation, host_id) = ready(&host);
    let guest = connect(&fixture.settings("resume-guest"), "Guest", Some(invitation));
    let (_, guest_id) = ready(&guest);
    approve(&host, &guest_id);
    members(&host, 2);
    members(&guest, 2);
    super::tests::join_fixture_voice(&[&host, &guest]);
    let monitor = crate::network_resume::Monitor::new(|_| {})?;
    let (contacts, _contact_messages) = tokio::sync::mpsc::channel(16);
    for room in [&host, &guest] {
        monitor.simulate_resume();
        crate::network_resume::forward_pending(
            &monitor,
            &crate::session::Queue(&contacts),
            Some(&crate::session::Queue(&room.commands)),
        );
    }
    // Text commands follow the resume commands in the same actor queues.
    message(&host, &guest, "После уведомления возобновления");
    message(&guest, &host, "Ответ без нового приглашения");
    let packet = campfire_audio::voice_codec::VoiceEncoder::new()?.encode(
        campfire_audio::voice_codec::VoiceHeader {
            session: 502,
            sequence: 0,
        },
        &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
    )?;
    for (sender, receiver, expected) in [(&host, &guest, host_id), (&guest, &host, guest_id)] {
        sender.audio.blocking_send(packet.clone())?;
        let (author, received) = receiver.audio_events.recv_timeout(Duration::from_secs(5))?;
        assert_eq!(author, expected);
        assert_eq!(received, packet);
    }
    stop(host);
    stop(guest);
    Ok(())
}

pub(crate) fn a_resumed_creator_recovers_a_returning_member_without_changing_its_own_address() {
    run_guest_recovery(false, RecoveryObservation::Membership).unwrap();
}

fn legacy_controls_at_chat_limit(
    runtime: &tokio::runtime::Runtime,
    host: &RoomHandle,
    guest: iroh::EndpointId,
    send: &mut iroh::endpoint::SendStream,
    template: &crate::chat::ChatMessage,
) -> anyhow::Result<()> {
    use super::{Presence, RoomMessage, protocol::write_wire};
    use std::sync::atomic::Ordering;

    // Pausing edits holds real writer permits. Fill the 128-slot archive up to
    // its eight reserved local slots, then stall one delivery and queue eight.
    const ARCHIVE_RECORDS: usize = 128 - 8;
    const BEFORE_CONTROL: usize = ARCHIVE_RECORDS + 1 + 8;
    // Consume the local echo before counting the incoming records.
    event_matching(
        host,
        |event| matches!(event, Event::Message(local) if local.id == template.id),
    );
    let accepted = host.chat_backlog.accepted_count();
    host.edits_full.store(true, Ordering::Release);
    let record = |index: usize| {
        let mut message = template.clone();
        message.id = super::random_id();
        message.text = format!("legacy {index}");
        RoomMessage::Text(message)
    };
    let write_burst = async {
        for index in 0..BEFORE_CONTROL {
            write_wire(send, &record(index)).await?;
        }
        for muted in [true, false] {
            write_wire(
                send,
                &RoomMessage::Presence(Presence {
                    muted,
                    ..Default::default()
                }),
            )
            .await?;
        }
        // A further record uses the read slot. It must survive the pause.
        write_wire(send, &record(BEFORE_CONTROL)).await
    };
    runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(5), write_burst).await })??;
    for muted in [true, false] {
        event_matching(host, |event| {
            assert!(!matches!(event, Event::Message(_)));
            matches!(event, Event::Members(members) if members.iter().any(|member|
                member.address.id == guest && member.presence.muted == muted))
        });
    }
    assert_eq!(
        host.chat_backlog.accepted_count(),
        accepted + ARCHIVE_RECORDS
    );
    host.edits_full.store(false, Ordering::Release);
    let author = guest.to_string();
    for index in 0..=BEFORE_CONTROL {
        let Event::Message(message) =
            event_matching(host, |event| matches!(event, Event::Message(_)))
        else {
            unreachable!()
        };
        assert_eq!(message.author, author);
        assert_eq!(message.text, format!("legacy {index}"));
    }
    Ok(())
}

fn legacy_chat_roundtrip(
    runtime: &tokio::runtime::Runtime,
    host: &RoomHandle,
    guest: iroh::EndpointId,
    send: &mut iroh::endpoint::SendStream,
    receive: &mut iroh::endpoint::RecvStream,
    close: Option<&iroh::endpoint::Connection>,
) -> anyhow::Result<()> {
    use super::{
        RoomMessage,
        protocol::{read_wire, write_wire},
    };
    use anyhow::ensure;
    use std::sync::atomic::Ordering;

    // This peer omits chat_stream in its hello, like releases up to 0.2.25.
    // Once the roster is confirmed, both directions must still use stream 0.
    host.commands
        .blocking_send(super::tests::text_command("old wire"))?;
    let message = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let RoomMessage::Text(message) = read_wire(receive).await? {
                    break Ok::<_, anyhow::Error>(message);
                }
            }
        })
        .await?
    })?;
    ensure!(message.text == "old wire");
    if close.is_none() {
        legacy_controls_at_chat_limit(runtime, host, guest, send, &message)?;
    }
    host.edits_full.store(true, Ordering::Release);
    runtime.block_on(async {
        write_wire(send, &RoomMessage::Text(message.clone())).await?;
        for number in 0..4 {
            let mut tail = message.clone();
            tail.id = super::random_id();
            tail.text = format!("tail {number}");
            write_wire(send, &RoomMessage::Text(tail)).await?;
        }
        // On this single stream, seeing the presence proves the receiver
        // decoded the entire preceding tail while its archive was paused.
        write_wire(
            send,
            &RoomMessage::Presence(super::Presence {
                muted: true,
                ..Default::default()
            }),
        )
        .await?;
        if close.is_none() {
            send.finish()?;
        }
        Ok::<_, anyhow::Error>(())
    })?;
    let guest_id = guest.to_string();
    super::tests::event_matching(host, |event| {
        assert!(!matches!(event, Event::Message(message) if message.author == guest_id));
        matches!(event, Event::Members(members) if members.iter().any(|member| member.address.id == guest && member.presence.muted))
    });
    if let Some(connection) = close {
        connection.close(0u32.into(), b"room closed");
    }
    // A disconnected peer must disappear before storage recovers. Keep the
    // backlog gated past the connection's 500 ms drain deadline. No traffic
    // or other participant is needed to wake delivery when it becomes ready.
    super::tests::event_matching(host, |event| {
        assert!(!matches!(event, Event::Message(message) if message.author == guest_id));
        matches!(event, Event::Members(members) if members.len() == 1)
    });
    ensure!(host.chat_backlog.pending());
    if close.is_some() {
        std::thread::sleep(Duration::from_millis(600));
    }
    host.edits_full.store(false, Ordering::Release);
    for expected in ["old wire", "tail 0", "tail 1", "tail 2", "tail 3"] {
        let event = super::tests::event_matching(
            host,
            |event| matches!(event, Event::Message(message) if message.author == guest_id),
        );
        ensure!(matches!(event, Event::Message(message) if message.text == expected));
    }
    Ok(())
}

pub(crate) fn restarted_creator_reaches_an_admitted_peer_that_advertised_a_stale_address()
-> anyhow::Result<()> {
    use super::{
        Member, RoomMessage,
        protocol::{read_wire, write_wire},
    };
    use anyhow::{Context, ensure};
    let fixture = Fixture::new();
    let settings = fixture.settings("creator");
    let start_host = |invitation| {
        super::start(
            settings.clone(),
            "Host".into(),
            invitation,
            crate::mode::EndpointMode::Loopback,
        )
    };
    let host = start_host(None);
    let (invitation, _) = ready(&host);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let guest = runtime.block_on(
        super::loopback_endpoint_builder()?
            .alpns(vec![super::ALPN.to_vec()])
            .bind(),
    )?;
    let unused = std::net::UdpSocket::bind("127.0.0.1:0")?;
    let advertised = iroh::EndpointAddr::new(guest.id()).with_ip_addr(unused.local_addr()?);
    let hello = |permit| RoomMessage::SecureHello {
        chat_stream: false,
        admission_delegations: vec![],
        access_decisions: vec![],
        invitation: Box::new(invitation.clone()),
        permit,
        grant: None,
        member: Box::new(Member {
            name: "Guest".into(),
            structured_calls: true,
            address: advertised.clone(),
            presence: Default::default(),
            contact: None,
        }),
    };
    let (connection, mut send, mut receive) = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let connection = guest.connect(invitation.host.clone(), super::ALPN).await?;
            let (mut send, receive) = connection.open_bi().await?;
            write_wire(&mut send, &hello(None)).await?;
            Ok::<_, anyhow::Error>((connection, send, receive))
        })
        .await
        .context("Guest did not send the initial hello")?
    })?;
    approve(&host, &guest.id().to_string());
    let RoomMessage::SecureHello {
        grant: Some(permit),
        ..
    } = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), read_wire(&mut receive))
            .await
            .context("Guest did not receive the admission grant")?
    })?
    else {
        anyhow::bail!("Expected creator's admission grant");
    };
    let confirmation = RoomMessage::Roster(vec![Member {
        name: "Guest".into(),
        structured_calls: true,
        address: advertised.clone(),
        presence: Default::default(),
        contact: None,
    }]);
    runtime.block_on(write_wire(&mut send, &confirmation))?;
    members(&host, 2);
    legacy_chat_roundtrip(&runtime, &host, guest.id(), &mut send, &mut receive, None)?;
    stop(host);
    drop((send, receive, connection));

    // The new creator endpoint has no volatile iroh routes. The guest only listens.
    let host = start_host(Some(invitation.clone()));
    let (current, _) = ready(&host);
    if current.host == invitation.host {
        host.commands.blocking_send(Command::NetworkChanged)?;
    }
    let recovered = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let connection = guest.accept().await.context("Guest closed")?.await?;
            ensure!(
                connection.remote_id() == invitation.host.id,
                "Unexpected creator identity"
            );
            let (mut send, mut receive) = connection.accept_bi().await?;
            ensure!(matches!(
                read_wire(&mut receive).await?,
                RoomMessage::SecureHello { .. }
            ));
            write_wire(&mut send, &hello(Some(*permit))).await?;
            write_wire(&mut send, &confirmation).await?;
            Ok::<_, anyhow::Error>((connection, send, receive))
        })
        .await
        .context("Creator did not recover using the authenticated direct path")?
    });
    let mut recovered = recovered;
    if let Ok((connection, send, receive)) = &mut recovered {
        members(&host, 2);
        legacy_chat_roundtrip(&runtime, &host, guest.id(), send, receive, Some(connection))?;
    }
    stop(host);
    runtime.block_on(guest.close());
    recovered?;
    Ok(())
}

#[derive(Clone, Copy)]
enum RecoveryObservation<'a> {
    Membership,
    Progress,
    IncomingTuple(&'a return_transmits::TransmitTrace),
}

fn run_guest_recovery(
    listen_only: bool,
    observation: RecoveryObservation<'_>,
) -> Result<(), String> {
    let fixture = Fixture::new();
    let host = connect(&fixture.settings("unchanged-host"), "Host", None);
    let (invitation, host_id) = ready(&host);
    let guest_settings = fixture.settings("returning-guest");
    let guest = connect(&guest_settings, "Guest", Some(invitation.clone()));
    let (_, guest_id) = ready(&guest);
    approve(&host, &guest_id);
    members(&host, 2);
    members(&guest, 2);
    super::tests::join_fixture_voice(&[&host, &guest]);
    let original_voice_route = host.audio.local_route().current();
    message(&guest, &host, "До потери маршрута");
    stop(guest);
    members(&host, 1);

    // The returning member cannot dial the creator using this obsolete hint.
    // Its saved identity, admission and listening port are preserved. The
    // running creator must initiate recovery on its confirmed reverse route.
    let blackhole = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut obsolete = invitation.clone();
    obsolete.host =
        iroh::EndpointAddr::new(invitation.host.id).with_ip_addr(blackhole.local_addr().unwrap());
    let storage = super::RoomStorage::fixture(&guest_settings, None);
    let guest = super::start_with_private_members(
        guest_settings,
        "Guest returned".into(),
        Some(obsolete),
        NetworkMode::LocalNetwork.into(),
        None,
        (None, storage),
        listen_only,
    );
    assert_eq!(ready(&guest).1, guest_id);
    members(&guest, 1);
    let baseline = (!matches!(observation, RecoveryObservation::Membership)).then(|| {
        [&host, &guest].map(|handle| {
            fixture_snapshot(handle, Duration::from_millis(500))
                .ok()
                .map(|snapshot| snapshot.socket)
        })
    });
    let handshakes = match observation {
        RecoveryObservation::IncomingTuple(trace) => trace.begin(&host, &guest),
        _ => None,
    };
    host.commands
        .blocking_send(Command::NetworkChanged)
        .unwrap();
    let mut transmit_measurement = None;
    if let Some(baseline) = baseline {
        let probe = return_destinations::ObsoleteDestination::new(&blackhole, &invitation.host);
        let outcome = observe_recovery(&host, &guest, baseline, probe, listen_only);
        if let RecoveryObservation::IncomingTuple(trace) = observation {
            transmit_measurement = Some(trace.report(&host, &guest, &invitation.host));
        }
        if let Err(reason) = outcome {
            return reverse_tuple::finish(
                host,
                guest,
                transmit_measurement,
                handshakes.as_deref(),
                Err(reason),
            );
        }
    } else {
        members(&host, 2);
        members(&guest, 2);
    }
    message(&host, &guest, "Создатель восстановил обратный маршрут");
    message(&guest, &host, "Без нового приглашения и нового допуска");
    super::tests::join_fixture_voice(&[&host, &guest]);
    assert_eq!(host.audio.local_route().current(), original_voice_route);
    let packet = campfire_audio::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            campfire_audio::voice_codec::VoiceHeader {
                session: 503,
                sequence: 0,
            },
            &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    for (sender, receiver, expected) in [(&host, &guest, host_id), (&guest, &host, guest_id)] {
        sender.audio.blocking_send(packet.clone()).unwrap();
        let (author, received) = receiver
            .audio_events
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(author, expected);
        assert_eq!(received, packet);
    }
    reverse_tuple::finish(
        host,
        guest,
        transmit_measurement,
        handshakes.as_deref(),
        Ok(()),
    )
}

pub(super) fn fixture_snapshot(
    handle: &RoomHandle,
    timeout: Duration,
) -> Result<FixtureSnapshot, &'static str> {
    let (reply, snapshot) = std::sync::mpsc::channel();
    if handle
        .commands
        .try_send(Command::InspectFixtureConnections(reply))
        .is_err()
    {
        return Err("snapshot command unavailable");
    }
    snapshot
        .recv_timeout(timeout)
        .map_err(|_| "actor snapshot timed out")
}

async fn await_guest_reply_phase(guest: &RoomHandle) -> anyhow::Result<()> {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let snapshot = fixture_snapshot(guest, remaining.min(Duration::from_millis(500)))
            .map(|snapshot| snapshot.phase)
            .unwrap_or_else(str::to_owned);
        if snapshot == "members=1, approvals=0, outgoing=[ReceiveHello]" {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        anyhow::ensure!(
            !remaining.is_zero(),
            "Expected ReceiveHello, last snapshot: {snapshot}"
        );
        tokio::time::sleep(remaining.min(Duration::from_millis(10))).await;
    }
}

fn observe_recovery(
    host: &RoomHandle,
    guest: &RoomHandle,
    baseline: [Option<SocketActivity>; 2],
    mut probe: return_destinations::ObsoleteDestination<'_>,
    listen_only: bool,
) -> Result<(), String> {
    let mut incoming = [None; 2];
    let started = std::time::Instant::now();
    let mut connected = [false; 2];
    let mut previous = [String::new(), String::new()];
    let mut traffic = [None; 2];
    while started.elapsed() < Duration::from_secs(15) {
        for (index, (role, handle)) in [("host", host), ("guest", guest)].into_iter().enumerate() {
            for event in handle.events.try_iter() {
                match event {
                    Event::Members(members) => connected[index] = members.len() == 2,
                    Event::AdmissionRequested { .. } => {
                        panic!("Recovery asked to approve an already admitted synthetic member")
                    }
                    _ => {}
                }
            }
            let snapshot = match fixture_snapshot(handle, Duration::from_millis(500)) {
                Ok(snapshot) => {
                    incoming[index] = Some(snapshot.incoming);
                    if index == 0 {
                        probe.observe_host(&snapshot.bound_sockets);
                    } else {
                        probe.observe_guest(&snapshot.bound_sockets, snapshot.socket.sent_v4);
                    }
                    traffic[index] = baseline[index].map(|start| snapshot.socket.since(start));
                    snapshot.phase
                }
                Err(error) => {
                    incoming[index] = None;
                    probe.missing_snapshot(index);
                    traffic[index] = None;
                    error.into()
                }
            };
            if snapshot != previous[index] {
                eprintln!(
                    "recovery {}ms {role}: {snapshot}, traffic={:?}",
                    started.elapsed().as_millis(),
                    traffic[index]
                );
                previous[index] = snapshot;
            }
        }
        if connected == [true, true] {
            eprintln!(
                "recovered socket counters host={:?}, guest={:?}",
                traffic[0], traffic[1]
            );
            eprintln!("return destinations {probe}, incoming_total={incoming:?}");
            if listen_only && !probe.silent_guest_verified() {
                return Err("Listening guest sent to obsolete destination or lacked a valid socket snapshot".into());
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!(
        "Recovery deadline: host [{}], guest [{}], socket counters={traffic:?}, return destinations {probe}, incoming_total={incoming:?}",
        previous[0], previous[1]
    ))
}

pub(crate) fn reverse_recovery_with_and_without_guest_dial() {
    let mut failures = [0; 2];
    for pair in 0..12 {
        for listen_only in [pair % 2 == 1, pair % 2 == 0] {
            eprintln!("recovery pair {} listen_only={listen_only}", pair + 1);
            if let Err(reason) = run_guest_recovery(listen_only, RecoveryObservation::Progress) {
                failures[usize::from(listen_only)] += 1;
                eprintln!("pair {} listen_only={listen_only}: {reason}", pair + 1);
            }
        }
    }
    eprintln!(
        "recovery failures normal={}/12 listen_only={}/12",
        failures[0], failures[1]
    );
    assert_eq!(failures, [0, 0]);
}

pub(crate) async fn network_change_closes_stalled_handshakes_and_starts_a_fresh_attempt()
-> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use base64::Engine;
    let fixture = Fixture::new();
    let identity = iroh::SecretKey::generate();
    let endpoint = super::loopback_endpoint_builder()?
        .secret_key(identity.clone())
        .alpns(vec![super::ALPN.to_vec()])
        .bind()
        .await?;
    let invitation = Invite::create(
        endpoint.addr(),
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([17u8; 32]),
        &identity,
    )?;
    let guest = connect(
        &fixture.settings("stalled-guest"),
        "Guest",
        Some(invitation),
    );
    let (_, guest_id) = ready(&guest);
    let accept = || async {
        endpoint
            .accept()
            .await
            .context("Fixture endpoint closed")?
            .await
            .map_err(anyhow::Error::from)
    };
    let first = tokio::time::timeout(Duration::from_secs(5), accept()).await??;
    let (_writing, mut reading) =
        tokio::time::timeout(Duration::from_secs(5), first.accept_bi()).await??;
    let hello = super::protocol::read_wire(&mut reading).await?;
    ensure!(matches!(
        hello,
        super::protocol::RoomMessage::SecureHello { .. }
    ));
    await_guest_reply_phase(&guest).await?;
    // The synthetic host intentionally withholds its reply. A network change
    // must close this setup rather than wait for the 140-second admission limit.
    guest.commands.send(Command::NetworkChanged).await?;
    tokio::time::timeout(Duration::from_secs(2), first.closed())
        .await
        .context("NetworkChanged left the obsolete handshake open")?;
    let second = tokio::time::timeout(Duration::from_secs(8), accept()).await??;
    ensure!(second.remote_id().to_string() == guest_id);
    ensure!(first.stable_id() != second.stable_id());
    let (_writing, mut reading) =
        tokio::time::timeout(Duration::from_secs(5), second.accept_bi()).await??;
    let hello = super::protocol::read_wire(&mut reading).await?;
    ensure!(matches!(
        hello,
        super::protocol::RoomMessage::SecureHello { .. }
    ));
    await_guest_reply_phase(&guest).await?;
    ensure!(
        !guest
            .events
            .try_iter()
            .any(|event| matches!(event, Event::Ready { .. }))
    );
    tokio::task::spawn_blocking(move || stop(guest)).await?;
    tokio::time::timeout(Duration::from_secs(2), second.closed()).await?;
    endpoint.close().await;
    Ok(())
}

#[cfg(windows)]
pub(crate) async fn saved_invitation_authenticates_room_using_only_its_public_route()
-> anyhow::Result<()> {
    use anyhow::{Context, ensure};

    let settings_path =
        std::env::var_os("CAMPFIRE_SAVED_ROOM_SETTINGS").context("No settings path supplied")?;
    let settings: serde_json::Value = serde_json::from_reader(std::fs::File::open(settings_path)?)?;
    let code = settings["last_invite"]
        .as_str()
        .context("No saved invitation")?;
    use sha2::{Digest, Sha256};
    let fingerprint = format!("{:x}", Sha256::digest(code.as_bytes()));
    ensure!(
        fingerprint.eq_ignore_ascii_case(&std::env::var("CAMPFIRE_SAVED_ROOM_INVITE_HASH")?),
        "The saved invitation differs from the pre-restart invitation"
    );
    let external_port: u16 = std::env::var("CAMPFIRE_SAVED_ROOM_PUBLIC_PORT")?.parse()?;
    let invite = Invite::parse(code).context("Saved invitation failed validation")?;
    invite.ensure_unexpired_at(super::timestamp())?;
    let external = invite
        .host
        .ip_addrs()
        .find(|address| address.port() == external_port && !address.ip().is_loopback())
        .copied()
        .context("Saved invitation has no route for the mapped UDP port")?;

    let choice = crate::vpn_bypass::connected_test_adapter()?;
    crate::vpn_bypass::configure(Some(&choice));
    let adapter = crate::vpn_bypass::active()
        .map_err(anyhow::Error::msg)?
        .context("No physical adapter")?;
    let endpoint = crate::mode::EndpointMode::LocalNetwork
        .builder()?
        .clear_ip_transports()
        .bind_addr((adapter.ipv4, 0))?
        .bind()
        .await?;
    let target = iroh::EndpointAddr::new(invite.host.id).with_ip_addr(external);
    let connected = tokio::time::timeout(
        Duration::from_secs(10),
        endpoint.connect(target, super::ALPN),
    )
    .await;
    let verified = match connected {
        Ok(Ok(connection)) => {
            let matches = connection.remote_id() == invite.host.id;
            connection.close(0u32.into(), b"probe complete");
            matches
        }
        _ => false,
    };
    endpoint.close().await;
    println!(
        "Saved invitation signature and lifetime verified; public QUIC route authenticated: {verified}"
    );
    ensure!(verified, "Saved public route was unreachable from this LAN");
    Ok(())
}
