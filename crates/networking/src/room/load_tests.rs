use super::start_automatically_approved_fixture as start;
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
pub(crate) mod resource_soak;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

fn text_command(text: impl Into<String>) -> Command {
    Command::Text {
        id: crate::identifiers::random_id(),
        channel: crate::chat::channels::TextChannel::General,
        text: text.into(),
        media: None,
        reply_to: None,
    }
}

pub(crate) fn run_mesh_scenario(peer_count: usize) {
    let started = Instant::now();
    let fixture_root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics");
    std::fs::create_dir_all(&fixture_root).unwrap();
    let root = fixture_root.join(format!("mesh-{}", random_id()));
    let directory = |index: usize| {
        let path = root.join(index.to_string()).join("DataCampfire/Settings");
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let host = start(directory(0), "Peer 0".into(), None, true);
    let invite = loop {
        match host.events.recv_timeout(Duration::from_secs(15)).unwrap() {
            Event::Ready { invite, .. } => break invite,
            Event::Status(Notice::Connection(Operation::Room, cause)) => {
                panic!("Failed to start room: {cause:?}")
            }
            _ => {}
        }
    };
    assert_eq!(
        Invite::parse(&invite.encode().unwrap()).unwrap().room_id(),
        invite.room_id()
    );
    let mut handles = vec![host];
    for index in 1..peer_count {
        handles.push(start(
            directory(index),
            format!("Peer {index}"),
            Some(invite.clone()),
            true,
        ));
    }
    let mut counts = vec![1; handles.len()];
    let mut peer_ids = vec![None; handles.len()];
    peer_ids[0] = Some(invite.host.id.to_string());
    let deadline =
        std::time::Instant::now() + Duration::from_secs(if peer_count <= 11 { 35 } else { 180 });
    while counts
        .iter()
        .any(|&member_count| member_count != peer_count)
    {
        for (peer_index, handle) in handles.iter().enumerate() {
            while let Ok(event) = handle.events.try_recv() {
                match event {
                    Event::Ready { own_id, .. } => peer_ids[peer_index] = Some(own_id),
                    Event::Members(members) => counts[peer_index] = members.len(),
                    Event::Status(status) if status != Notice::Clear => {
                        eprintln!("peer {peer_index}: {status:?}");
                    }
                    _ => {}
                }
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Mesh did not converge: {counts:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    crate::load_profile::record_phase(crate::load_profile::Phase::MeshReady);
    for (peer_index, handle) in handles.iter().enumerate() {
        handle
            .commands
            .blocking_send(text_command(format!("hello-{peer_index}")))
            .unwrap();
    }
    let mut messages = vec![HashSet::new(); handles.len()];
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while messages.iter().any(|set| set.len() != peer_count) {
        for (peer_index, handle) in handles.iter().enumerate() {
            while let Ok(event) = handle.events.try_recv() {
                if let Event::Message(message) = event {
                    messages[peer_index].insert(message.text);
                }
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Missing messages: {:?}",
            messages
                .iter()
                .map(|message_set| message_set.len())
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    crate::load_profile::record_phase(crate::load_profile::Phase::ChatReady);
    let packet = campfire_audio::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            campfire_audio::voice_codec::VoiceHeader {
                session: 42,
                sequence: 0,
            },
            &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    super::tests::join_fixture_voice(&handles.iter().collect::<Vec<_>>());
    handles[0].audio.blocking_send(packet.clone()).unwrap();
    for handle in handles.iter().skip(1) {
        let (_, received) = handle
            .audio_events
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(received, packet);
    }
    // One independently encoded frame per author checks every authenticated
    // voice path without opening microphones or assuming lossless datagrams.
    let voice_packets: Vec<_> = (0..peer_count)
        .map(|index| {
            campfire_audio::voice_codec::VoiceEncoder::new()
                .unwrap()
                .encode(
                    campfire_audio::voice_codec::VoiceHeader {
                        session: 1000 + index as u64,
                        sequence: 0,
                    },
                    &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
                )
                .unwrap()
        })
        .collect();
    let mut voice_authors = vec![HashSet::new(); peer_count];
    for attempt in 0..3 {
        for (handle, packet) in handles.iter().zip(&voice_packets) {
            handle.audio.blocking_send(packet.clone()).unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            for (receiver_index, handle) in handles.iter().enumerate() {
                while let Ok((author, received)) = handle.audio_events.try_recv() {
                    let author_index = peer_ids
                        .iter()
                        .position(|identifier| identifier.as_ref() == Some(&author))
                        .expect("Voice author must belong to the authenticated mesh");
                    assert_ne!(receiver_index, author_index);
                    assert_eq!(received, voice_packets[author_index]);
                    voice_authors[receiver_index].insert(author_index);
                }
            }
            if voice_authors
                .iter()
                .all(|authors| authors.len() == peer_count - 1)
                || Instant::now() >= deadline
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if voice_authors
            .iter()
            .all(|authors| authors.len() == peer_count - 1)
        {
            println!(
                "Voice reachability: {peer_count} authors, {} attempt(s)",
                attempt + 1
            );
            break;
        }
    }
    assert!(
        voice_authors
            .iter()
            .all(|authors| authors.len() == peer_count - 1),
        "Missing voice paths: {:?}",
        voice_authors.iter().map(HashSet::len).collect::<Vec<_>>()
    );
    crate::load_profile::record_phase(crate::load_profile::Phase::VoiceReady);
    let payload: Vec<u8> = (0..2 * 1024 * 1024)
        .map(|peer_index| (peer_index % 251) as u8)
        .collect();
    let original = root.join("test attachment.bin");
    std::fs::write(&original, &payload).unwrap();
    handles[0]
        .commands
        .blocking_send(Command::OfferFiles {
            clipboard_images: Vec::new(),
            paths: vec![original.clone()],
            text: String::new(),
            channel: Default::default(),
        })
        .unwrap();
    let (author, attachment) = loop {
        match handles[1]
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
            Event::Message(message) if message.has_files() => {
                break (
                    message.author.clone(),
                    message.files().next().unwrap().clone(),
                );
            }
            Event::Status(status) => eprintln!("file: {status:?}"),
            _ => {}
        }
    };
    std::fs::write(original, b"changed after offer").unwrap();
    let request = crate::files::DownloadRequest::from(attachment.clone());
    let transfer = request.progress();
    handles[1]
        .commands
        .blocking_send(Command::Download {
            peer: author,
            request,
        })
        .unwrap();
    loop {
        match handles[1]
            .events
            .recv_timeout(Duration::from_secs(15))
            .unwrap()
        {
            Event::FileSaved { path, .. } => {
                assert!(
                    path.canonicalize()
                        .unwrap()
                        .starts_with(root.join("1/DataCampfire/Files").canonicalize().unwrap())
                );
                assert_eq!(std::fs::read(path).unwrap(), payload);
                let snapshot = transfer.snapshot();
                assert_eq!(
                    snapshot.phase,
                    crate::files::progress::TransferPhase::Complete
                );
                assert_eq!(snapshot.transferred, payload.len() as u64);
                break;
            }
            Event::Status(Notice::DownloadFailed) => panic!("Attachment download failed"),
            _ => {}
        }
    }
    handles[1]
        .commands
        .blocking_send(Command::VerifyFile(attachment.clone()))
        .unwrap();
    loop {
        if let Event::FileVerified { id, result } = handles[1]
            .events
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
        {
            assert_eq!(id, attachment.id);
            assert!(result.is_ok(), "{result:?}");
            break;
        }
    }
    crate::load_profile::record_phase(crate::load_profile::Phase::FilesReady);
    let host_id = invite.host.id.to_string();
    handles[1]
        .commands
        .blocking_send(Command::Watch {
            peer: host_id,
            enabled: true,
        })
        .unwrap();
    // Video transport: 4K metadata, ordered GOPs and sixty paced packets.
    let keyframe = crate::video_wire::EncodedVideoPacket {
        codec: Default::default(),
        session: 1,
        sequence: 0,
        timestamp: 0,
        width: 3840,
        height: 2160,
        keyframe: true,
        payload: Bytes::from_static(&[0, 0, 0, 1, 0x65, 1, 2]),
    }
    .pack()
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while handles[0].video_send_pressure.feedback().viewers != 1 {
        assert!(std::time::Instant::now() < deadline, "Missing watcher");
        std::thread::sleep(Duration::from_millis(5));
    }
    // A delayed queue may still contain the former source's last IDR.
    let mut previous = crate::video_wire::EncodedVideoPacket::parse(keyframe.clone()).unwrap();
    previous.session = 9;
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let stale = crate::video_wire::CapturedVideo::new(previous.pack().unwrap(), stopped);
    stop.send(true).unwrap();
    handles[0].screen.blocking_send(stale).unwrap();
    loop {
        handles[0]
            .screen
            .blocking_send(keyframe.clone().into())
            .unwrap();
        if let Ok((_, packet)) = handles[1]
            .screen_events
            .recv_timeout(Duration::from_millis(100))
        {
            assert_eq!(packet, keyframe);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "No keyframe received");
    }
    let mut received_video = 0;
    for sequence in 1..=60u64 {
        let frame = crate::video_wire::EncodedVideoPacket {
            codec: Default::default(),
            session: 1,
            sequence,
            timestamp: sequence * 1_000_000 / 60,
            width: 3840,
            height: 2160,
            keyframe: false,
            payload: Bytes::from_static(&[0, 0, 0, 1, 0x41, 3, 4]),
        }
        .pack()
        .unwrap();
        handles[0]
            .screen
            .blocking_send(frame.clone().into())
            .unwrap();
        let (_, received) = handles[1]
            .screen_events
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert_eq!(received, frame);
        received_video += 1;
        std::thread::sleep(Duration::from_millis(16));
    }
    assert_eq!(received_video, 60);
    let mut sound = vec![0; 980];
    sound[..4].copy_from_slice(b"CFA2");
    let sound = Bytes::from(sound);
    let audience = handles[0].video_send_pressure.audio_audience().unwrap();
    // Stale data after a complete unsubscribe, then after a source switch
    // with an unchanged audience. Neither packet may reach the listener.
    for (generation, stopped) in [(audience.wrapping_sub(1), false), (audience, true)] {
        let mut stale = sound.to_vec();
        stale[4] = 9;
        let packet = campfire_audio::desktop_capture::CapturedAudio::fixture(
            generation,
            stopped,
            stale.into(),
        );
        handles[0].system_audio.blocking_send(packet).unwrap();
    }
    handles[0].send_screen_audio(sound.clone()).unwrap();
    let (_, received) = handles[1]
        .system_audio_events
        .recv_timeout(Duration::from_secs(3))
        .unwrap();
    assert_eq!(received, sound);
    assert!(
        handles[2]
            .system_audio_events
            .recv_timeout(Duration::from_millis(150))
            .is_err(),
        "Audio leaked to a participant who is not watching"
    );
    assert!(
        handles[1].system_audio_events.try_recv().is_err(),
        "Late audio from the old audience"
    );
    for member in &handles[2..] {
        assert!(
            member.screen_events.try_recv().is_err(),
            "Unexpected video at a non-viewer"
        );
        assert!(
            member.system_audio_events.try_recv().is_err(),
            "Unexpected audio at a non-viewer"
        );
    }
    crate::load_profile::record_phase(crate::load_profile::Phase::MediaReady);
    let mut bad_invite = invite;
    bad_invite.secret = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    let stranger = start(directory(99), "Wrong invite".into(), Some(bad_invite), true);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        while let Ok(event) = stranger.events.try_recv() {
            if let Event::Members(members) = event {
                assert_eq!(members.len(), 1);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    stranger.stop_and_wait().unwrap();
    drop(stranger);
    // The original host can leave; existing direct links must keep working.
    let creator = handles.remove(0);
    creator.stop_and_wait().unwrap();
    drop(creator);
    handles[0]
        .commands
        .blocking_send(text_command("host-left"))
        .unwrap();
    let mut received = vec![false; handles.len()];
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while received.iter().any(|got| !got) {
        for (peer_index, handle) in handles.iter().enumerate() {
            while let Ok(event) = handle.events.try_recv() {
                if let Event::Message(message) = event
                    && message.text == "host-left"
                {
                    received[peer_index] = true;
                }
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Chat stopped after host left"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    crate::load_profile::record_phase(crate::load_profile::Phase::CreatorLeft);
    println!(
        "All {peer_count} node transport checks completed before final cleanup in {:.2}s",
        started.elapsed().as_secs_f64()
    );
    // Stop the remaining test nodes together. Otherwise still-running peers
    // keep retrying the cached addresses of nodes being shut down serially.
    for handle in &handles {
        let _ = handle.commands.blocking_send(Command::Stop);
    }
    for handle in &handles {
        handle.stop_and_wait().unwrap();
    }
    drop(handles);
    let root = root.canonicalize().unwrap();
    let fixture_root = fixture_root.canonicalize().unwrap();
    assert!(root != fixture_root && root.starts_with(&fixture_root));
    std::fs::remove_dir_all(root).unwrap();
    crate::load_profile::record_phase(crate::load_profile::Phase::Closed);
    println!(
        "Loopback load scenario {peer_count}: complete mesh, messages, voice, file hash, video metadata and creator departure verified in {:.2}s",
        started.elapsed().as_secs_f64()
    );
}
