use super::{
    Command, Event, Fixture, NetworkMode, approve, connect, event_matching, members, message,
    ready, stop,
};
use crate::room::{self, admission::Permit, admission_tests::members_with_timeout};
use campfire_application::room::admission::AdmissionFailure;
use iroh::{EndpointAddr, SecretKey};
use std::{net::UdpSocket, path::Path, sync::mpsc, time::Duration};

fn save_historical_admission(
    path: &Path,
    invitation: &room::Invite,
    owner: &SecretKey,
    key: &SecretKey,
    issued: u64,
) {
    let permit = Permit::issue_at(invitation, owner, key.public(), issued);
    let directory = path.join("RoomAdmission");
    std::fs::create_dir_all(&directory).unwrap();
    crate::storage::save_json(
        &directory.join(format!("{}.permit.json", invitation.room_id())),
        &permit,
    )
    .unwrap();
}

pub(crate) fn two_pairs_recover_after_a_wrong_room_handshake() {
    let fixture = Fixture::new();
    let host_path = fixture.settings("owner");
    let returning_path = fixture.settings("returning");
    let owner = SecretKey::generate();
    std::fs::write(host_path.join("identity.key"), owner.to_bytes()).unwrap();
    let host = connect(&host_path, "Owner", None);
    let (original, host_id) = ready(&host);
    let returning = connect(&returning_path, "Returning", Some(original));
    let (_, returning_id) = ready(&returning);
    approve(&host, &returning_id);
    members(&host, 2);
    members(&returning, 2);
    host.commands
        .blocking_send(Command::CreateInvitation(room::InvitationLifetime::OneHour))
        .unwrap();
    let Event::InvitationUpdated(mut invitation) = event_matching(
        &host,
        |event| matches!(event, Event::InvitationUpdated(invite) if invite.participant_routes.iter().any(|route| route.id.to_string() == returning_id)),
    ) else {
        unreachable!()
    };
    stop(returning);
    stop(host);

    // Both groups only have expired links, from different issues. Their
    // membership receipts were written by the previous client format.
    let past = room::timestamp() - 30 * 86_400;
    invitation
        .renew_at(&owner, room::InvitationLifetime::OneHour, past)
        .unwrap();
    let neighbor_path = fixture.settings("neighbor");
    let partner_path = fixture.settings("partner");
    for path in [&neighbor_path, &partner_path] {
        let key = SecretKey::generate();
        std::fs::write(path.join("identity.key"), key.to_bytes()).unwrap();
        save_historical_admission(path, &invitation, &owner, &key, past);
    }

    // Only the owner has a working route to the other pair. The two guests
    // know one another but the creator address in their old invitation is dead.
    let stale = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut isolated = invitation.clone();
    invitation
        .renew_at(&owner, room::InvitationLifetime::SevenDays, past + 86_400)
        .unwrap();
    isolated.host =
        iroh::EndpointAddr::new(invitation.host.id).with_ip_addr(stale.local_addr().unwrap());
    std::fs::remove_file(
        returning_path
            .join("RoomPeers")
            .join(format!("{}.json", invitation.room_id())),
    )
    .unwrap();
    invitation.participant_routes.clear();
    let returning = connect(&returning_path, "Returning", Some(isolated.clone()));
    assert_eq!(ready(&returning).1, returning_id);
    // Keep the crossing one-way. An incoming QUIC attempt can otherwise teach
    // the guest a fresh route even when the room handshake itself is refused.
    let (completed, blocked) = mpsc::channel();
    returning
        .commands
        .blocking_send(Command::BlockFixtureDial {
            peer: invitation.host.id,
            completed,
        })
        .unwrap();
    blocked.recv_timeout(Duration::from_secs(5)).unwrap();
    returning
        .commands
        .blocking_send(Command::NetworkChanged)
        .unwrap();
    let neighbor = connect(&neighbor_path, "Neighbor", Some(isolated));
    let (_, neighbor_id) = ready(&neighbor);
    members(&returning, 2);
    members(&neighbor, 2);
    let (armed, armed_result) = mpsc::channel();
    let (observed, denied) = mpsc::channel();
    returning
        .commands
        .blocking_send(Command::RetryFixtureAdmissionOnce {
            peer: invitation.host.id,
            failure: AdmissionFailure::InvitationWrongRoom,
            armed,
            observed,
        })
        .unwrap();
    armed_result.recv_timeout(Duration::from_secs(5)).unwrap();

    let host = connect(&host_path, "Owner", Some(invitation));
    let (current, actual_host_id) = ready(&host);
    assert_eq!(actual_host_id, host_id);
    denied.recv_timeout(Duration::from_secs(8)).unwrap();
    let partner = connect(&partner_path, "Partner", Some(current));
    let (_, partner_id) = ready(&partner);
    members(&partner, 2);
    members(&host, 2);
    message(&partner, &host, "First pair is connected");
    message(&neighbor, &returning, "Second pair is connected");

    let clients = [&host, &partner, &returning, &neighbor];
    for participant in clients {
        members_with_timeout(participant, 4, Duration::from_secs(36));
    }
    room::tests::join_fixture_voice(&clients);
    let identities = [host_id, partner_id, returning_id, neighbor_id];
    let mut encoder = campfire_audio::voice_codec::VoiceEncoder::new().unwrap();
    for (index, speaker) in clients.iter().enumerate() {
        let packet = encoder
            .encode(
                campfire_audio::voice_codec::VoiceHeader {
                    session: 521,
                    sequence: index as u64,
                },
                &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
            )
            .unwrap();
        speaker.audio.blocking_send(packet.clone()).unwrap();
        for (other, listener) in clients.iter().enumerate() {
            if other == index {
                continue;
            }
            let (author, received) = listener
                .audio_events
                .recv_timeout(Duration::from_secs(4))
                .unwrap();
            assert_eq!(author, identities[index]);
            assert_eq!(received, packet);
        }
    }
    message(&neighbor, &partner, "Across the split");
    message(&partner, &neighbor, "Back across the split");
    for participant in [partner, neighbor, returning, host] {
        stop(participant);
    }
}

pub(crate) fn reverse_connection_restores_the_guest_permit() {
    let fixture = Fixture::new();
    let guest_path = fixture.settings("guest");
    let host = connect(&fixture.settings("owner"), "Owner", None);
    let (invitation, _) = ready(&host);
    let guest = connect(&guest_path, "Guest", Some(invitation.clone()));
    let (_, guest_id) = ready(&guest);
    approve(&host, &guest_id);
    members(&host, 2);
    members(&guest, 2);
    stop(guest);
    members(&host, 1);
    let permit_file = guest_path
        .join("RoomAdmission")
        .join(format!("{}.permit.json", invitation.room_id()));
    std::fs::remove_file(&permit_file).unwrap();
    host.commands
        .blocking_send(Command::CreateInvitation(room::InvitationLifetime::OneHour))
        .unwrap();
    let Event::InvitationUpdated(renewed) = event_matching(
        &host,
        |event| matches!(event, Event::InvitationUpdated(updated) if updated.validity.automatic_admission),
    ) else {
        unreachable!()
    };
    let storage = room::RoomStorage::fixture(&guest_path, None);
    let guest = room::start_with_private_members(
        guest_path,
        "Guest".into(),
        Some(invitation.clone()),
        NetworkMode::LocalNetwork.into(),
        None,
        (None, storage),
        true,
    );
    assert_eq!(ready(&guest).1, guest_id);
    host.commands
        .blocking_send(Command::NetworkChanged)
        .unwrap();
    members(&host, 2);
    event_matching(
        &guest,
        |event| matches!(event, Event::InvitationUpdated(updated) if updated.validity == renewed.validity),
    );
    members(&guest, 2);
    message(&host, &guest, "Reverse handshake finished");
    let permit: Permit = serde_json::from_slice(
        &std::fs::read(permit_file)
            .expect("Creator-initiated handshake left the guest with no permit"),
    )
    .unwrap();
    permit
        .verify(&invitation, guest_id.parse().unwrap())
        .unwrap();
    stop(guest);
    stop(host);
}

pub(crate) fn former_members_rejoin_after_a_month_without_the_owner_or_a_fresh_link() {
    // Either an existing (including pre-upgrade) creator signature, or a
    // first meeting under a live automatic invitation while the owner was away.
    for creator_signed in [true, false] {
        rejoin_after_a_month(creator_signed);
    }
}

fn rejoin_after_a_month(creator_signed: bool) {
    use campfire_application::room::notice::{ConnectionCause, Notice, Operation};
    let fixture = Fixture::new();
    let owner = SecretKey::generate();
    let absent = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut invitation = room::Invite::create(
        EndpointAddr::new(owner.public()).with_ip_addr(absent.local_addr().unwrap()),
        "p".repeat(43),
        &owner,
    )
    .unwrap();
    invitation
        .enable_automatic_admission(&owner, room::InvitationLifetime::OneHour)
        .unwrap();
    let old = room::timestamp() - 30 * 86_400;
    let mut expired = invitation.clone();
    expired
        .renew_at(&owner, room::InvitationLifetime::OneHour, old)
        .unwrap();
    let paths = [fixture.settings("first"), fixture.settings("second")];
    let identities = [SecretKey::generate(), SecretKey::generate()];
    for (path, key) in paths.iter().zip(&identities) {
        std::fs::write(path.join("identity.key"), key.to_bytes()).unwrap();
        if creator_signed {
            save_historical_admission(path, &expired, &owner, key, old);
        }
    }
    if creator_signed {
        invitation = expired.clone();
    }
    let first = connect(&paths[0], "First", Some(invitation.clone()));
    ready(&first);
    let Event::Members(initial) =
        event_matching(&first, |event| matches!(event, Event::Members(_)))
    else {
        unreachable!()
    };
    invitation.include_participants([&initial[0].address]);
    let second = connect(&paths[1], "Second", Some(invitation));
    ready(&second);
    for handle in [&first, &second] {
        members(handle, 2);
    }
    message(&first, &second, "First successful session");
    stop(second);
    stop(first);
    // Only the authenticated route cache remains. Neither saved link has
    // a guest address. Age the fixture data, never the machine clock.
    for path in &paths {
        let file = path
            .join("RoomPeers")
            .join(format!("{}.json", expired.room_id()));
        let mut saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved["routes"].as_array().unwrap().len(), 1);
        saved["routes"][0]["confirmed_at"] = old.into();
        crate::storage::save_json(&file, &saved).unwrap();
    }
    let mut saved_link = expired.clone();
    if !creator_signed {
        // Even a previously saved manual link to the same room must not
        // prevent the two participants from recognizing one another.
        saved_link =
            room::Invite::create(expired.host.clone(), expired.secret.clone(), &owner).unwrap();
        saved_link
            .renew_at(&owner, room::InvitationLifetime::OneHour, old)
            .unwrap();
    }
    let first = connect(&paths[0], "First again", Some(saved_link.clone()));
    let second = connect(&paths[1], "Second again", Some(saved_link));
    for (handle, key) in [(&first, &identities[0]), (&second, &identities[1])] {
        assert_eq!(ready(handle).1, key.public().to_string());
        members(handle, 2);
    }
    message(&first, &second, "Same keys after a month");
    message(&second, &first, "No new invitation");

    // A stranger with the same name, expired invitation and a real address
    // has neither the original private key nor verified prior admission.
    expired.include_participants([&initial[0].address]);
    let outsider = connect(&fixture.settings("outsider"), "Second", Some(expired));
    ready(&outsider);
    event_matching(&outsider, |event| {
        matches!(
            event,
            Event::Status(Notice::Connection(
                Operation::Dial,
                ConnectionCause::Admission(AdmissionFailure::InvitationExpired)
            ))
        )
    });
    message(&first, &second, "The original pair is still connected");
    for handle in [outsider, second, first] {
        stop(handle);
    }
}
