use super::*;
use crate::networking::room::{
    Command, Event, Invite, Member, RoomHandle, random_id, start_automatically_approved_fixture,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[test]
fn viewer_lists_follow_each_publisher_and_clear_on_unwatch_disconnect_and_stop() {
    let fixture_parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
    let root = fixture_parent.join(format!("stream-viewers-{}", random_id()));
    let profile = |name: &str| {
        let directory = root.join(name).join("DataCampfire/Settings");
        std::fs::create_dir_all(&directory).unwrap();
        directory
    };
    let host = start_automatically_approved_fixture(profile("host"), "Host".into(), None, true);
    let (host_id, invite) = ready(&host);
    let alice = start_automatically_approved_fixture(
        profile("alice"),
        "Alice".into(),
        Some(invite.clone()),
        true,
    );
    let bob =
        start_automatically_approved_fixture(profile("bob"), "Bob".into(), Some(invite), true);
    let (alice_id, _) = ready(&alice);
    let (bob_id, _) = ready(&bob);
    for handle in [&host, &alice, &bob] {
        wait_for_members(handle, |members| members.len() == 3);
    }
    set_sharing(&host, true);
    set_sharing(&alice, true);
    watch(&bob, host_id, true);
    watch(&bob, host_id, true);
    watch(&bob, alice_id, true);
    watch(&alice, host_id, true);
    wait_for_viewers(&host, host_id, true, &[alice_id, bob_id]);
    wait_for_members(&bob, |members| {
        has_viewers(members, host_id, true, &[alice_id, bob_id])
            && has_viewers(members, alice_id, true, &[bob_id])
    });
    assert_eq!(host.video_send_pressure.feedback().viewers, 2);
    assert_eq!(alice.video_send_pressure.feedback().viewers, 1);
    watch(&alice, host_id, false);
    wait_for_viewers(&host, host_id, true, &[bob_id]);
    assert_eq!(host.video_send_pressure.feedback().viewers, 1);
    watch(&alice, host_id, true);
    wait_for_viewers(&host, host_id, true, &[alice_id, bob_id]);
    alice.stop_and_wait().unwrap();
    drop(alice);
    wait_for_viewers(&host, host_id, true, &[bob_id]);
    assert_eq!(host.video_send_pressure.feedback().viewers, 1);
    set_sharing(&host, false);
    wait_for_viewers(&bob, host_id, false, &[]);
    assert_eq!(host.video_send_pressure.feedback().viewers, 0);
    set_sharing(&host, true);
    wait_for_viewers(&bob, host_id, true, &[]);
    bob.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
    drop((bob, host));
    assert!(root.starts_with(&fixture_parent));
    std::fs::remove_dir_all(root).unwrap();
}

fn ready(handle: &RoomHandle) -> (EndpointId, Invite) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if let Event::Ready { own_id, invite } = handle
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("Room did not start")
        {
            return (own_id.parse().unwrap(), invite);
        }
    }
}

fn wait_for_members(handle: &RoomHandle, expected: impl Fn(&[Member]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if let Event::Members(members) = handle
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("Expected room membership update")
            && expected(&members)
        {
            return;
        }
    }
}

fn has_viewers(
    members: &[Member],
    publisher: EndpointId,
    sharing: bool,
    viewers: &[EndpointId],
) -> bool {
    members.iter().any(|member| {
        member.address.id == publisher
            && member.presence.sharing == sharing
            && member.presence.stream_viewers.len() == viewers.len()
            && viewers
                .iter()
                .all(|viewer| member.presence.stream_viewers.contains(viewer))
    })
}

fn wait_for_viewers(
    handle: &RoomHandle,
    publisher: EndpointId,
    sharing: bool,
    viewers: &[EndpointId],
) {
    wait_for_members(handle, |members| {
        has_viewers(members, publisher, sharing, viewers)
    });
}

fn set_sharing(handle: &RoomHandle, sharing: bool) {
    handle
        .commands
        .blocking_send(Command::Presence(Presence {
            sharing,
            ..Presence::default()
        }))
        .unwrap();
}

fn watch(handle: &RoomHandle, publisher: EndpointId, enabled: bool) {
    handle
        .commands
        .blocking_send(Command::Watch {
            peer: publisher.to_string(),
            enabled,
        })
        .unwrap();
}
