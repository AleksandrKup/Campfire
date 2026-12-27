use super::*;
use crate::identifiers::random_id;
use crate::room::{
    Command, Event, Invite, Member, RoomHandle, start_automatically_approved_fixture,
};
use std::time::{Duration, Instant};

pub(crate) fn viewer_lists_follow_each_publisher_and_clear_on_unwatch_disconnect_and_stop() {
    let fixture_parent = crate::storage::test_fixture_root();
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
    let pressure = SendPressureSample {
        blocked_writes: 17,
        delay_samples: 8,
        loss_samples: 3,
    };
    let mut sharing = Presence {
        sharing: true,
        ..Presence::default()
    };
    sharing.report_stream_pressure(Some(pressure));
    host.commands
        .blocking_send(Command::Presence(sharing))
        .unwrap();
    let mut previous_broadcast = None;
    wait_for_members(&bob, |members| {
        let host = members.iter().find(|member| {
            member.address.id == host_id && member.presence.stream_pressure() == Some(pressure)
        });
        previous_broadcast = host.and_then(|member| member.presence.broadcast_id);
        host.is_some()
    });
    let previous_broadcast = previous_broadcast.expect("publisher advertised its active broadcast");
    let sample = crate::room::ViewerStreamSample {
        publisher: host_id,
        received_fps: 60,
        decoded_fps: 59,
        presented_fps: 25,
        received_kbps: 12_000,
        rtt_ms: Some(6),
        outbound_loss_basis_points: Some(20),
        route: Some(crate::connection_status::Route::Direct),
        dropped: crate::room::ViewerStreamDrops {
            before_present: 34,
            ..Default::default()
        },
        recent_presentation: Some(campfire_application::media_statistics::RecentPresentation {
            replaced: 70,
            longest_gap_ms: 85,
        }),
        screen_audio_playout: Some(
            campfire_application::media_statistics::ScreenAudioStatistics::default(),
        ),
    };
    let voice_sample = crate::room::VoiceLinkSample {
        speaker: alice_id,
        playout: campfire_application::media_statistics::VoicePlayoutStatistics {
            jitter_ms: 5,
            target_buffer_ms: 60,
            queued_ms: 40,
            late_packets: 2,
            concealed_frames: 1,
            trimmed_packets: 0,
        },
        rtt_ms: Some(9),
    };
    bob.commands
        .blocking_send(Command::Presence(Presence {
            media_sample_id: Some(1),
            viewer_stream_samples: vec![sample.clone()],
            voice_link_samples: vec![voice_sample.clone()],
            ..Presence::default()
        }))
        .unwrap();
    for observer in [&host, &alice] {
        wait_for_members(observer, |members| {
            members.iter().any(|member| {
                member.address.id == bob_id
                    && member.presence.media_sample_id == Some(1)
                    && member.presence.viewer_stream_samples.as_slice()
                        == std::slice::from_ref(&sample)
                    && member.presence.voice_link_samples.as_slice()
                        == std::slice::from_ref(&voice_sample)
            })
        });
    }
    bob.commands
        .blocking_send(Command::Presence(Presence::default()))
        .unwrap();
    wait_for_members(&host, |members| {
        members.iter().any(|member| {
            member.address.id == bob_id
                && member.presence.viewer_stream_samples.is_empty()
                && member.presence.voice_link_samples.is_empty()
        })
    });
    watch(&alice, host_id, false);
    wait_for_viewers(&host, host_id, true, &[bob_id]);
    assert_eq!(host.video_send_pressure.feedback().viewers, 1);
    watch(&alice, host_id, true);
    wait_for_viewers(&host, host_id, true, &[alice_id, bob_id]);
    alice.stop_and_wait().unwrap();
    drop(alice);
    wait_for_viewers(&host, host_id, true, &[bob_id]);
    assert_eq!(host.video_send_pressure.feedback().viewers, 1);
    let (cleared, mut receipt) = tokio::sync::oneshot::channel();
    host.commands
        .blocking_send(Command::ShareStopped {
            presence: Presence::default(),
            cleared,
        })
        .unwrap();
    wait_for_viewers(&host, host_id, false, &[]);
    receipt
        .try_recv()
        .expect("the actor must confirm the stop before publishing the local update");
    assert_eq!(host.video_send_pressure.feedback().viewers, 0);
    wait_for_members(&bob, |members| {
        has_viewers(members, host_id, false, &[])
            && members.iter().any(|member| {
                member.address.id == host_id && member.presence.stream_pressure().is_none()
            })
    });
    // Simulate a delayed subscription for the old broadcast. The following
    // presence uses the same ordered control stream and marks its delivery.
    watch(&bob, host_id, true);
    bob.commands
        .blocking_send(Command::Presence(Presence {
            display_name: Some("Bob after stop".into()),
            ..Default::default()
        }))
        .unwrap();
    wait_for_members(&host, |members| {
        members
            .iter()
            .any(|member| member.address.id == bob_id && member.name == "Bob after stop")
    });
    assert_eq!(host.video_send_pressure.feedback().viewers, 0);
    set_sharing(&host, true);
    let mut current_broadcast = None;
    wait_for_members(&bob, |members| {
        current_broadcast = members
            .iter()
            .find(|member| member.address.id == host_id)
            .and_then(|member| member.presence.broadcast_id);
        has_viewers(members, host_id, true, &[])
    });
    assert!(current_broadcast.is_some() && current_broadcast != Some(previous_broadcast));
    // Keep an old monitor alive across a fast restart. The previous request
    // must not be silently upgraded to a subscription for a different source.
    use campfire_application::screen_share::VideoPacketSink;
    use std::sync::Arc;
    struct Monitor;
    impl VideoPacketSink for Monitor {
        fn submit(&self, _: bytes::Bytes) -> bool {
            false
        }
    }
    let input: Arc<dyn VideoPacketSink> = Arc::new(Monitor);
    bob.screen_delivery.watch(
        &host_id.to_string(),
        Arc::downgrade(&input),
        Some(previous_broadcast),
    );
    watch(&bob, host_id, true);
    bob.commands
        .blocking_send(Command::Presence(Presence {
            display_name: Some("Bob after restart".into()),
            ..Default::default()
        }))
        .unwrap();
    wait_for_members(&host, |members| {
        members
            .iter()
            .any(|member| member.address.id == bob_id && member.name == "Bob after restart")
    });
    assert_eq!(host.video_send_pressure.feedback().viewers, 0);
    bob.screen_delivery.watch(
        &host_id.to_string(),
        Arc::downgrade(&input),
        current_broadcast,
    );
    watch(&bob, host_id, true);
    wait_for_viewers(&host, host_id, true, &[bob_id]);
    set_sharing(&host, false);
    wait_for_viewers(&host, host_id, false, &[]);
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

fn wait_for_members(handle: &RoomHandle, mut expected: impl FnMut(&[Member]) -> bool) {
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

pub(crate) fn hevc_uses_capabilities_of_every_current_viewer() {
    let root = crate::storage::test_fixture_root().join(format!("hevc-viewers-{}", random_id()));
    let profile = |name: &str| {
        let directory = root.join(name).join("DataCampfire/Settings");
        std::fs::create_dir_all(&directory).unwrap();
        directory
    };
    let host = start_automatically_approved_fixture(profile("host"), "Host".into(), None, true);
    let (host_id, invitation) = ready(&host);
    let alice = start_automatically_approved_fixture(
        profile("alice"),
        "Alice".into(),
        Some(invitation.clone()),
        true,
    );
    let (alice_id, _) = ready(&alice);
    let bob =
        start_automatically_approved_fixture(profile("bob"), "Bob".into(), Some(invitation), true);
    let (bob_id, _) = ready(&bob);
    for handle in [&host, &alice, &bob] {
        wait_for_members(handle, |members| members.len() == 3);
    }
    let advertise = |handle: &RoomHandle, hevc_decode| {
        handle
            .commands
            .blocking_send(Command::Presence(Presence {
                sharing: true,
                hevc_decode,
                ..Presence::default()
            }))
            .unwrap()
    };
    advertise(&host, true);
    watch(&alice, host_id, true);
    watch(&bob, host_id, true);
    wait_for_viewers(&host, host_id, true, &[alice_id, bob_id]);
    assert!(!host.video_send_pressure.feedback().hevc_compatible);
    advertise(&alice, true);
    wait_for_members(&host, |members| {
        members
            .iter()
            .any(|member| member.address.id == alice_id && member.presence.hevc_decode)
    });
    assert!(!host.video_send_pressure.feedback().hevc_compatible);
    advertise(&bob, true);
    let wait = |expected| {
        let deadline = Instant::now() + Duration::from_secs(8);
        while host.video_send_pressure.feedback().hevc_compatible != expected {
            assert!(
                Instant::now() < deadline,
                "HEVC compatibility did not become {expected}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(true);
    advertise(&bob, false);
    wait(false);
    watch(&bob, host_id, false);
    wait(true);
    advertise(&host, false);
    wait(false);
    // Drop requests asynchronous shutdown; wait before deleting the profiles
    // so the final peer-address writes cannot race with directory removal.
    bob.stop_and_wait().unwrap();
    alice.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
    drop(bob);
    drop(alice);
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}
