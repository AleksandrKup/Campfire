use super::{
    Command, Event, Presence, RoomHandle,
    admission_tests::{approve, directory, ready},
    tests::event_matching,
};
use campfire_infrastructure::profile_avatar::{AvatarDigest, ProfileAvatar};

pub(crate) fn room_avatars_are_requested_by_digest_and_follow_the_authenticated_member() {
    let root = directory("avatars");
    std::fs::create_dir_all(root.join("host")).unwrap();
    std::fs::create_dir_all(root.join("guest")).unwrap();
    let host = super::start(root.join("host"), "Same name".into(), None, true);
    let (invite, host_id) = ready(&host);
    let original = ProfileAvatar::solid_for_test([20, 50, 220, 255]);
    let updated = ProfileAvatar::solid_for_test([200, 100, 30, 255]);
    host.commands
        .blocking_send(Command::SetAvatar(Some(original.clone())))
        .unwrap();
    wait_for_avatar_digest(&host, &host_id, Some(original.digest()), None);

    let guest = super::start(root.join("guest"), "Same name".into(), Some(invite), true);
    let (_, guest_id) = ready(&guest);
    approve(&host, &guest_id);
    wait_for_avatar_digest(&guest, &host_id, Some(original.digest()), None);
    assert!(
        guest
            .events
            .try_iter()
            .all(|event| !matches!(event, Event::Avatar { .. })),
        "Presence must not carry a bitmap"
    );
    request_avatar(&guest, &guest_id, original.digest());
    request_avatar(&guest, &host_id, [0; 32]);
    request_avatar(&guest, &host_id, original.digest());
    assert_received(&guest, &host_id, &original);

    host.commands
        .blocking_send(Command::Presence(Presence {
            display_name: Some("Renamed host".into()),
            ..Default::default()
        }))
        .unwrap();
    wait_for_avatar_digest(
        &guest,
        &host_id,
        Some(original.digest()),
        Some("Renamed host"),
    );

    host.commands
        .blocking_send(Command::SetAvatar(Some(updated.clone())))
        .unwrap();
    wait_for_avatar_digest(&guest, &host_id, Some(updated.digest()), None);
    request_avatar(&guest, &host_id, original.digest());
    request_avatar(&guest, &host_id, updated.digest());
    assert_received(&guest, &host_id, &updated);

    host.commands
        .blocking_send(Command::SetAvatar(None))
        .unwrap();
    wait_for_avatar_digest(&guest, &host_id, None, Some("Renamed host"));
    guest.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

fn wait_for_avatar_digest(
    handle: &RoomHandle,
    peer: &str,
    digest: Option<AvatarDigest>,
    name: Option<&str>,
) {
    event_matching(handle, |event| {
        matches!(event, Event::Members(members) if members.iter().any(|member| {
            member.address.id.to_string() == peer
                && member.presence.avatar_digest == digest
                && name.is_none_or(|name| member.name == name)
        }))
    });
}

fn request_avatar(handle: &RoomHandle, peer: &str, digest: AvatarDigest) {
    handle
        .commands
        .blocking_send(Command::FetchAvatar {
            peer: peer.into(),
            digest,
        })
        .unwrap();
}

fn assert_received(handle: &RoomHandle, expected_peer: &str, expected_avatar: &ProfileAvatar) {
    let Event::Avatar { peer, avatar } =
        event_matching(handle, |event| matches!(event, Event::Avatar { .. }))
    else {
        unreachable!()
    };
    assert_eq!(peer, expected_peer);
    assert_eq!(&avatar, expected_avatar);
}
