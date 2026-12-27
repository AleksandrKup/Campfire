use crate::call_states::{CallOutcome, CallSignal};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use std::time::Duration;
use tokio::sync::mpsc;

use super::connections::{Handshake, establish_connection};
use super::protocol::{read_wire, write_wire};
use super::start_automatically_approved_fixture as start;
use super::*;

pub(super) fn text_command(text: impl Into<String>) -> Command {
    Command::Text {
        id: crate::identifiers::random_id(),
        channel: crate::chat::channels::TextChannel::General,
        text: text.into(),
        media: None,
        reply_to: None,
    }
}

pub(super) fn join_fixture_voice(handles: &[&RoomHandle]) {
    let channel = crate::voice_channels::VoiceChannel::General;
    for handle in handles {
        handle.audio.select_channel(Some(channel));
    }
    let epochs: std::collections::HashSet<_> = handles
        .iter()
        .map(|handle| handle.audio.local_route().current().epoch().unwrap().get())
        .collect();
    for handle in handles {
        event_matching(
            handle,
            |event| matches!(event, Event::Members(members) if members.iter().filter(|member| member.presence.voice && member.presence.voice_channel == Some(channel) && epochs.contains(&member.presence.voice_epoch)).count() == epochs.len()),
        );
    }
}

pub(crate) fn real_quic_delivers_one_message_with_all_files_and_downloads_each_snapshot() {
    use crate::chat::channels::TextChannel;
    use image::ImageEncoder;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("batch-quic-{}", random_id()));
    for directory in ["host", "guest", "first", "second"] {
        std::fs::create_dir_all(root.join(directory)).unwrap();
    }
    let host = start(root.join("host"), "Host".into(), None, true);
    let Event::Ready {
        invite,
        own_id: host_id,
    } = event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(root.join("guest"), "Guest".into(), Some(invite), true);
    event_matching(
        &guest,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    let paths = vec![
        root.join("first/Одинаковое.txt"),
        root.join("second/Одинаковое.txt"),
        root.join("empty.bin"),
    ];
    let mut payloads = vec![vec![42_u8; 32768], b"other contents".to_vec(), Vec::new()];
    for (path, bytes) in paths.iter().zip(&payloads) {
        std::fs::write(path, bytes).unwrap();
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&[40, 70, 90, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    payloads.push(png.clone());
    host.commands
        .blocking_send(Command::OfferFiles {
            clipboard_images: vec![png.into()],
            paths: paths.clone(),
            channel: TextChannel::Media,
            text: "Файлы и изображение вместе".into(),
        })
        .unwrap();
    host.commands
        .blocking_send(text_command("Another channel"))
        .unwrap();
    let Event::Message(message) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.has_files()),
    ) else {
        unreachable!()
    };
    assert_eq!(message.channel, TextChannel::Media);
    assert_eq!(message.text, "Файлы и изображение вместе");
    assert_eq!(message.author, host_id);
    assert_eq!(message.files().count(), 4);
    assert!(message.valid_files());
    assert_eq!(message.attachments[0].name, message.attachments[1].name);
    assert!(message.attachments[3].name.ends_with(".png"));
    assert!(
        serde_json::to_value(&message)
            .unwrap()
            .get("image_previews")
            .is_none()
    );
    // Later source changes cannot alter an already offered snapshot.
    std::fs::write(&paths[0], b"changed original").unwrap();
    for (attachment, expected) in message.files().zip(&payloads) {
        guest
            .commands
            .blocking_send(Command::Download {
                peer: host_id.clone(),
                request: attachment.clone().into(),
            })
            .unwrap();
        let Event::FileSaved { path, .. } = event_matching(
            &guest,
            |event| matches!(event, Event::FileSaved { id, .. } if id == &attachment.id),
        ) else {
            unreachable!()
        };
        assert_eq!(std::fs::read(&path).unwrap(), *expected);
        assert_eq!(
            path.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy(),
            attachment.id
        );
    }
    assert!(
        !guest
            .events
            .try_iter()
            .any(|event| matches!(event, Event::Message(other) if other.id == message.id))
    );
    std::fs::create_dir_all(root.join("Chats")).unwrap();
    let history = crate::history::new_storage(root.join("Chats"));
    let room = "c".repeat(64);
    history.append(&room, &message, 1).unwrap();
    let records = history.load(&room).unwrap();
    assert_eq!(records[0].message.attachments, message.attachments);
    assert_eq!(records[0].message.channel, TextChannel::Media);
    guest.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
}

pub(crate) fn chat_pressure_never_blocks_watch_or_voice_route_and_then_drains_in_order() {
    use crate::voice_channels::VoiceChannel;
    use std::sync::atomic::Ordering;
    let root = crate::storage::test_fixture_root().join(format!("chat-control-{}", random_id()));
    let settings = |name: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let host = start(settings("host"), "Host".into(), None, true);
    let (invitation, host_id) = super::admission_tests::ready(&host);
    let guest = start(settings("guest"), "Guest".into(), Some(invitation), true);
    let (_, guest_id) = super::admission_tests::ready(&guest);
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len()==2),
    );
    join_fixture_voice(&[&host, &guest]);
    host.commands
        .blocking_send(Command::Presence(Presence {
            sharing: true,
            ..Default::default()
        }))
        .unwrap();
    event_matching(
        &guest,
        |event| matches!(event, Event::Members(members) if members.iter().any(|member| member.presence.sharing)),
    );

    // More than the legacy reserve, without filling a normal outbound queue.
    const RECORDS: usize = 24;
    host.edits_full.store(true, Ordering::Release);
    for index in 0..RECORDS {
        guest
            .commands
            .blocking_send(text_command(index.to_string()))
            .unwrap();
    }
    event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == (RECORDS - 1).to_string()),
    );
    guest
        .commands
        .blocking_send(Command::Watch {
            peer: host_id.clone(),
            enabled: true,
        })
        .unwrap();
    guest.audio.select_channel(Some(VoiceChannel::Games));
    event_matching(&host, |event| {
        assert!(!matches!(event, Event::Message(_)));
        matches!(event, Event::Members(members) if
            members.iter().any(|member| member.address.id.to_string() == guest_id && member.presence.voice_channel == Some(VoiceChannel::Games)) &&
            members.iter().any(|member| member.address.id.to_string() == host_id && member.presence.stream_viewers.iter().any(|peer| peer.to_string() == guest_id)))
    });
    guest
        .commands
        .blocking_send(Command::Watch {
            peer: host_id.clone(),
            enabled: false,
        })
        .unwrap();
    event_matching(&host, |event| {
        assert!(!matches!(event, Event::Message(_)));
        matches!(event, Event::Members(members) if members.len() == 2 && members.iter().any(|member| member.address.id.to_string() == host_id && member.presence.stream_viewers.is_empty()))
    });

    // The control stream can overtake chat. Wait for authorization of all
    // parsed messages, then close the peer while the archive is still gated.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while host.chat_backlog.accepted_count() < RECORDS {
        assert!(std::time::Instant::now() < deadline, "Chat intake stalled");
        std::thread::sleep(Duration::from_millis(5));
    }
    host.commands
        .blocking_send(text_command("from host"))
        .unwrap();
    let Event::Message(original) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "from host"),
    ) else {
        unreachable!()
    };
    // A published local edit was already applied by the session. It must
    // reach the viewer without occupying another pending archive slot.
    let change = crate::chat::revisions::new_message_change(
        &original,
        &host_id,
        crate::chat::revisions::MessageOperation::Edit {
            text: "edited".into(),
        },
    )
    .unwrap();
    host.commands
        .blocking_send(Command::ChangeMessage(change))
        .unwrap();
    event_matching(
        &guest,
        |event| matches!(event, Event::MessageChanged { author, .. } if author == &host_id),
    );
    guest.stop_and_wait().unwrap();
    event_matching(&host, |event| {
        assert!(!matches!(event, Event::Message(_)));
        matches!(event, Event::Members(members) if members.len() == 1)
    });
    assert_eq!(host.chat_backlog.accepted_count(), RECORDS + 1);
    host.edits_full.store(false, Ordering::Release);
    for index in 0..RECORDS {
        let Event::Message(message) =
            event_matching(&host, |event| matches!(event, Event::Message(_)))
        else {
            unreachable!()
        };
        assert_eq!(message.text, index.to_string());
        assert_eq!(message.author, guest_id);
    }
    let local = event_matching(&host, |event| matches!(event, Event::Message(_)));
    assert!(
        matches!(local, Event::Message(message) if message.author == host_id && message.text == "from host")
    );
    host.stop_and_wait().unwrap();
}

pub(crate) fn outgoing_media_continues_while_chat_history_write_and_room_events_are_blocked() {
    use crate::video_wire::EncodedVideoPacket;
    use campfire_audio::voice_codec::{FRAME_SAMPLES, VoiceEncoder, VoiceHeader};
    use std::time::Instant;

    let root = crate::storage::test_fixture_root().join(format!("slow-chat-{}", random_id()));
    let host_settings = root.join("host/DataCampfire/Settings");
    let guest_settings = root.join("guest/DataCampfire/Settings");
    let chats = root.join("host/DataCampfire/Chats");
    for directory in [&host_settings, &guest_settings, &chats] {
        std::fs::create_dir_all(directory).unwrap();
    }
    let history = crate::history::new_storage(chats);
    let storage = super::RoomStorage::fixture(&host_settings, Some(Arc::new(history.clone())));
    let host = super::start_with_private_members(
        host_settings,
        "Host".into(),
        None,
        true.into(),
        None,
        (None, storage),
        false,
    );
    let (invitation, host_id) = super::admission_tests::ready(&host);
    let room_id = invitation.room_id();
    let guest = super::start(guest_settings, "Guest".into(), Some(invitation), true);
    let (_, guest_id) = super::admission_tests::ready(&guest);
    super::admission_tests::approve(&host, &guest_id);
    join_fixture_voice(&[&host, &guest]);
    host.commands
        .blocking_send(Command::Presence(Presence {
            sharing: true,
            ..Default::default()
        }))
        .unwrap();
    guest
        .commands
        .blocking_send(Command::Watch {
            peer: host_id.clone(),
            enabled: true,
        })
        .unwrap();
    event_matching(&host, |event| {
        matches!(event, Event::Members(members) if members.iter().any(|member|
            member.address.id.to_string() == host_id
            && member.presence.stream_viewers.iter().any(|id| id.to_string() == guest_id)
        ))
    });
    let mut encoder = VoiceEncoder::new().unwrap();
    let mut send_voice = |sequence| {
        let packet = encoder
            .encode(
                VoiceHeader {
                    session: 1,
                    sequence,
                },
                &[500; FRAME_SAMPLES],
            )
            .unwrap();
        let sent_at = Instant::now();
        host.audio.blocking_send(packet.clone()).unwrap();
        let (author, received) = guest
            .audio_events
            .recv_timeout(Duration::from_millis(500))
            .expect("Voice must not wait for the room event queue");
        assert_eq!(author, host_id);
        assert_eq!(received, packet);
        sent_at.elapsed()
    };
    send_voice(0);
    let send_screen = |sequence: u64| {
        let keyframe = sequence == 1;
        let frame = EncodedVideoPacket {
            codec: Default::default(),
            session: 1,
            sequence,
            timestamp: sequence * 20_000,
            width: 3840,
            height: 2160,
            keyframe,
            payload: if keyframe {
                Bytes::from_static(&[0, 0, 1, 0x65, 1, 2])
            } else {
                Bytes::from_static(&[0, 0, 1, 0x41, 3, 4])
            },
        }
        .pack()
        .unwrap();
        let mut audio = vec![0; 980];
        audio[..4].copy_from_slice(b"CFA2");
        audio[4..12].copy_from_slice(&1_u64.to_be_bytes());
        audio[12..20].copy_from_slice(&sequence.to_be_bytes());
        let audio = Bytes::from(audio);
        host.screen.blocking_send(frame.clone().into()).unwrap();
        host.send_screen_audio(audio.clone()).unwrap();
        let (publisher, received) = guest
            .screen_events
            .recv_timeout(Duration::from_millis(500))
            .expect("Screen video must not wait for the room event queue");
        assert_eq!((publisher, received), (host_id.clone(), frame));
        let (publisher, received) = guest
            .system_audio_events
            .recv_timeout(Duration::from_millis(500))
            .expect("Screen audio must not wait for the room event queue");
        assert_eq!((publisher, received), (host_id.clone(), audio));
    };

    let history_pause = history.pause_appends();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut index = 0;
    loop {
        assert!(
            Instant::now() < deadline,
            "Room command queue never backed up"
        );
        match host
            .commands
            .try_send(text_command(format!("Pending chat message {index}")))
        {
            Ok(()) => index += 1,
            Err(mpsc::error::TrySendError::Full(_)) => {
                std::thread::sleep(Duration::from_millis(60));
                if host.commands.capacity() == 0 {
                    break;
                }
            }
            Err(error) => panic!("Room command queue closed: {error}"),
        }
    }
    let mut slowest = Duration::ZERO;
    for sequence in 1..=50 {
        assert_eq!(
            host.commands.capacity(),
            0,
            "The room is still backpressured"
        );
        slowest = slowest.max(send_voice(sequence));
        send_screen(sequence);
        std::thread::sleep(Duration::from_millis(20));
    }
    println!(
        "Media under chat backpressure: 50/50 voice packets, 50/50 screen frames, 50/50 screen audio packets. Slowest voice delivery {:.1} ms",
        slowest.as_secs_f64() * 1000.0
    );
    assert!(history.load(&room_id).unwrap().is_empty());
    drop(history_pause);
    event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "Pending chat message 0"),
    );
    assert!(!history.load(&room_id).unwrap().is_empty());
    guest.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
}

pub(crate) fn real_quic_deleting_a_message_stops_new_downloads_without_leaving_the_room() {
    use crate::chat::revisions::MessageOperation;
    let root = crate::storage::test_fixture_root().join(format!("file-revocation-{}", random_id()));
    let host_settings = root.join("host/DataCampfire/Settings");
    let guest_settings = root.join("guest/DataCampfire/Settings");
    for directory in [&host_settings, &guest_settings] {
        std::fs::create_dir_all(directory).unwrap();
    }
    let source = root.join("sample.txt");
    std::fs::write(&source, "Sample attachment").unwrap();
    let host = start(host_settings, "Host".into(), None, true);
    let (invitation, host_id) = super::admission_tests::ready(&host);
    let guest = start(guest_settings, "Guest".into(), Some(invitation), true);
    super::admission_tests::members(&guest, 2);
    super::admission_tests::members(&host, 2);
    host.commands
        .blocking_send(Command::OfferFiles {
            paths: vec![source],
            clipboard_images: vec![],
            channel: Default::default(),
            text: String::new(),
        })
        .unwrap();
    let Event::Message(message) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.has_files()),
    ) else {
        unreachable!()
    };
    let attachment = message.files().next().unwrap().clone();
    host.commands
        .blocking_send(Command::ChangeMessage(
            crate::chat::revisions::new_message_change(
                &message,
                &host_id,
                MessageOperation::Delete,
            )
            .unwrap(),
        ))
        .unwrap();
    event_matching(&guest, |event| {
        matches!(
            event,
            Event::MessageChanged { change, .. } if change.message_id == message.id
        )
    });
    guest
        .commands
        .blocking_send(Command::Download {
            peer: host_id,
            request: attachment.into(),
        })
        .unwrap();
    event_matching(&guest, |event| match event {
        Event::FileSaved { .. } => panic!("A deleted attachment was served"),
        Event::Status(Notice::DownloadFailed) => true,
        _ => false,
    });
    host.commands
        .blocking_send(text_command("Still connected"))
        .unwrap();
    event_matching(&guest, |event| {
        matches!(
            event,
            Event::Message(message) if message.text == "Still connected"
        )
    });
    guest.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
}

pub(crate) fn real_quic_reactions_bind_actor_to_connection_and_remain_idempotent() {
    use crate::chat::{
        MessageKey,
        reactions::{ReactionBook, ReactionChange, ReactionEmoji, valid_reaction_author},
    };
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("reactions-{}", random_id()));
    let settings = |name: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let host = start(settings("host"), "Host".into(), None, true);
    let Event::Ready {
        invite,
        own_id: host_id,
    } = event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(settings("guest"), "Guest".into(), Some(invite), true);
    let Event::Ready {
        own_id: guest_id, ..
    } = event_matching(&guest, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("Reaction target"))
        .unwrap();
    let Event::Message(message) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "Reaction target"),
    ) else {
        unreachable!()
    };
    let target = MessageKey::from(&message);
    let mut book = ReactionBook::default();
    for enabled in [true, true, false, false, true] {
        guest
            .commands
            .blocking_send(Command::Reaction(ReactionChange {
                target: target.clone(),
                emoji: ReactionEmoji::Fire,
                enabled,
            }))
            .unwrap();
        let Event::Reaction { actor, change } =
            event_matching(&host, |event| matches!(event, Event::Reaction { .. }))
        else {
            unreachable!()
        };
        assert_eq!(actor, guest_id);
        assert_eq!(change.target, target);
        assert_eq!(change.enabled, enabled);
        book.set(&actor, &change, valid_reaction_author).unwrap();
        assert_eq!(
            book.actors(&target, ReactionEmoji::Fire)
                .map_or(0, |actors| actors.len()),
            usize::from(enabled)
        );
    }
    host.commands
        .blocking_send(Command::Reaction(ReactionChange {
            target: target.clone(),
            emoji: ReactionEmoji::Fire,
            enabled: true,
        }))
        .unwrap();
    let Event::Reaction { actor, change } = event_matching(
        &guest,
        |event| matches!(event, Event::Reaction { actor, .. } if actor == &host_id),
    ) else {
        unreachable!()
    };
    book.set(&actor, &change, valid_reaction_author).unwrap();
    assert_eq!(book.actors(&target, ReactionEmoji::Fire).unwrap().len(), 2);
    host.stop_and_wait().unwrap();
    guest.stop_and_wait().unwrap();
}

pub(crate) fn real_quic_text_and_asynchronous_file_preparation_keep_the_selected_channel() {
    use crate::chat::channels::TextChannel;
    let root = crate::storage::initialize()
        .unwrap()
        .settings
        .join("Diagnostics")
        .join(format!("channels-{}", random_id()));
    let settings = |name: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let host = start(settings("host"), "Host".into(), None, true);
    let Event::Ready {
        invite,
        own_id: host_id,
    } = event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(settings("guest"), "Guest".into(), Some(invite), true);
    event_matching(
        &guest,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(Command::Text {
            id: crate::identifiers::random_id(),
            channel: TextChannel::Games,
            text: "Game channel".into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    let Event::Message(game) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "Game channel"),
    ) else {
        unreachable!()
    };
    assert_eq!(game.channel, TextChannel::Games);
    let source = root.join("synthetic.bin");
    std::fs::write(&source, vec![42_u8; 32_768]).unwrap();
    host.commands
        .blocking_send(Command::OfferFiles {
            clipboard_images: Vec::new(),
            paths: vec![source],
            text: String::new(),
            channel: TextChannel::Media,
        })
        .unwrap();
    host.commands
        .blocking_send(Command::Text {
            id: crate::identifiers::random_id(),
            channel: TextChannel::General,
            text: "Switched back".into(),
            media: None,
            reply_to: None,
        })
        .unwrap();
    let Event::Message(file) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.has_files()),
    ) else {
        unreachable!()
    };
    assert_eq!(file.channel, TextChannel::Media);
    guest
        .commands
        .blocking_send(Command::Download {
            peer: host_id,
            request: file.files().next().unwrap().clone().into(),
        })
        .unwrap();
    let Event::FileSaved { path, .. } =
        event_matching(&guest, |event| matches!(event, Event::FileSaved { .. }))
    else {
        unreachable!()
    };
    assert_eq!(std::fs::read(path).unwrap(), vec![42_u8; 32_768]);
}

pub(crate) fn message_changes_bind_the_author_to_the_connection_and_deliver_edits_and_deletion() {
    check_last_deletion(false);
    check_last_deletion(true);
}

fn check_last_deletion(save_in_progress: bool) {
    use crate::chat::revisions::MessageOperation;
    let root = crate::storage::test_fixture_root()
        .join(format!("message-changes-network-{}", random_id()));
    let settings = |name: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let host = start(settings("host"), "Host".into(), None, true);
    let Event::Ready {
        invite,
        own_id: host_id,
    } = event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(settings("guest"), "Guest".into(), Some(invite), true);
    let Event::Ready {
        own_id: guest_id, ..
    } = event_matching(&guest, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("Исходный текст"))
        .unwrap();
    let Event::Message(mut original) = event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "Исходный текст"),
    ) else {
        unreachable!()
    };
    let Event::Message(mut received) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.id == original.id),
    ) else {
        unreachable!()
    };
    let edit = crate::chat::revisions::new_message_change(
        &original,
        &host_id,
        MessageOperation::Edit {
            text: "Исправленный текст".into(),
        },
    )
    .unwrap();
    host.commands
        .blocking_send(Command::ChangeMessage(edit.clone()))
        .unwrap();
    let Event::MessageChanged { author, change } = event_matching(
        &guest,
        |event| matches!(event, Event::MessageChanged { author, .. } if author == &host_id),
    ) else {
        unreachable!()
    };
    assert!(change.apply_to(&author, &mut received).unwrap());
    assert_eq!(received.text, "Исправленный текст");
    edit.apply_to(&host_id, &mut original).unwrap();
    let mut forged = edit.clone();
    forged.version.counter += 1;
    forged.operation = MessageOperation::Edit {
        text: "Чужая правка".into(),
    };
    guest
        .commands
        .blocking_send(Command::ChangeMessage(forged))
        .unwrap();
    let Event::MessageChanged { author, change } = event_matching(
        &host,
        |event| matches!(event, Event::MessageChanged { author, .. } if author == &guest_id),
    ) else {
        unreachable!()
    };
    assert!(change.apply_to(&author, &mut original).is_err());
    assert_eq!(original.text, "Исправленный текст");
    let deletion =
        crate::chat::revisions::new_message_change(&original, &host_id, MessageOperation::Delete)
            .unwrap();
    if save_in_progress {
        // The disk write completes only after the old room has stopped
        // accepting new commands. An existing reservation can still publish.
        let sender = host.commands.clone();
        let slot = sender.clone().try_reserve_owned().unwrap();
        let save = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !sender.is_closed() {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
            slot.send(Command::ChangeMessage(deletion));
        });
        host.stop_and_wait().unwrap();
        save.join().unwrap();
    } else {
        host.commands
            .blocking_send(Command::ChangeMessage(deletion))
            .unwrap();
        host.stop_and_wait().unwrap();
    }
    let Event::MessageChanged { author, change } = event_matching(
        &guest,
        |event| matches!(event, Event::MessageChanged { author, change } if author == &host_id && matches!(change.operation, MessageOperation::Delete)),
    ) else {
        unreachable!()
    };
    change.apply_to(&author, &mut received).unwrap();
    assert!(received.is_deleted() && received.text.is_empty());
    guest.commands.blocking_send(Command::Stop).unwrap();
    guest.stop_and_wait().unwrap();
    drop(guest);
    drop(host);
    assert!(root.starts_with(crate::storage::test_fixture_root()));
    std::fs::remove_dir_all(root).unwrap();
}

pub(crate) fn selected_room_call_rings_only_chosen_peers_and_an_empty_selection_never_broadcasts() {
    let root = crate::storage::test_fixture_root().join(format!("selected-call-{}", random_id()));
    let settings = |name: &str| {
        let path = root.join(name).join("DataCampfire/Settings");
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let host = start(settings("host"), "Host".into(), None, true);
    let Event::Ready {
        invite,
        own_id: host_id,
    } = event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let first = start(
        settings("first"),
        "First".into(),
        Some(invite.clone()),
        true,
    );
    let Event::Ready {
        own_id: first_id, ..
    } = event_matching(&first, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let second = start(settings("second"), "Second".into(), Some(invite), true);
    let Event::Ready {
        own_id: second_id, ..
    } = event_matching(&second, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    for handle in [&host, &first, &second] {
        event_matching(
            handle,
            |event| matches!(event, Event::Members(members) if members.len() == 3),
        );
    }
    host.commands
        .blocking_send(Command::Ring {
            channel: crate::voice_channels::VoiceChannel::General,
            call_id: random_id(),
            recipients: Some(std::collections::BTreeSet::from([first_id.clone()])),
        })
        .unwrap();
    event_matching(&first, |event| matches!(event, Event::Ring { .. }));
    let Event::OutgoingRoomCall { targets, .. } = event_matching(&host, |event| {
        matches!(event, Event::OutgoingRoomCall { .. })
    }) else {
        unreachable!()
    };
    assert_eq!(
        targets
            .iter()
            .map(|member| member.address.id.to_string())
            .collect::<Vec<_>>(),
        vec![first_id.clone()]
    );
    let assert_no_ring_before = |handle: &RoomHandle, marker: &str| {
        loop {
            let event = handle.events.recv_timeout(Duration::from_secs(8)).unwrap();
            assert!(
                !matches!(event, Event::Ring { .. }),
                "Unselected participant received a call"
            );
            if matches!(event, Event::Message(message) if message.text == marker) {
                break;
            }
        }
    };
    host.commands
        .blocking_send(text_command("after-first-selection"))
        .unwrap();
    assert_no_ring_before(&second, "after-first-selection");
    event_matching(
        &first,
        |event| matches!(event, Event::Message(message) if message.text == "after-first-selection"),
    );

    host.commands
        .blocking_send(Command::Ring {
            channel: crate::voice_channels::VoiceChannel::General,
            call_id: random_id(),
            recipients: Some(Default::default()),
        })
        .unwrap();
    let Event::OutgoingRoomCall { targets, .. } = event_matching(&host, |event| {
        matches!(event, Event::OutgoingRoomCall { .. })
    }) else {
        unreachable!()
    };
    assert!(targets.is_empty());
    host.commands
        .blocking_send(text_command("after-empty-selection"))
        .unwrap();
    for handle in [&first, &second] {
        assert_no_ring_before(handle, "after-empty-selection");
    }

    first
        .audio
        .select_channel(Some(crate::voice_channels::VoiceChannel::General));
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.iter().any(|member| member.address.id.to_string() == first_id && member.presence.voice)),
    );
    host.commands
        .blocking_send(Command::Ring {
            channel: crate::voice_channels::VoiceChannel::General,
            call_id: random_id(),
            recipients: Some(std::collections::BTreeSet::from([
                first_id,
                second_id.clone(),
                host_id,
                "missing".into(),
            ])),
        })
        .unwrap();
    event_matching(&second, |event| matches!(event, Event::Ring { .. }));
    let Event::OutgoingRoomCall { targets, .. } = event_matching(&host, |event| {
        matches!(event, Event::OutgoingRoomCall { .. })
    }) else {
        unreachable!()
    };
    assert_eq!(
        targets
            .iter()
            .map(|member| member.address.id.to_string())
            .collect::<Vec<_>>(),
        vec![second_id]
    );
    host.commands
        .blocking_send(text_command("after-voice-filter"))
        .unwrap();
    assert_no_ring_before(&first, "after-voice-filter");
    for handle in [&host, &first, &second] {
        handle.commands.blocking_send(Command::Stop).unwrap();
    }
    for handle in [host, first, second] {
        handle.stop_and_wait().unwrap();
    }
    std::fs::remove_dir_all(root).unwrap();
}

pub(crate) fn local_network_room_requires_admission_and_delivers_chat_and_voice_by_ip() {
    use crate::mode::NetworkMode;
    let root = crate::storage::test_fixture_root().join(format!("direct-room-{}", random_id()));
    for profile in ["host", "guest"] {
        std::fs::create_dir_all(root.join(profile).join("DataCampfire/Settings")).unwrap();
    }
    let host = super::start(
        root.join("host/DataCampfire/Settings"),
        "Host".into(),
        None,
        NetworkMode::LocalNetwork,
    );
    let Event::Ready {
        invite,
        own_id: host_id,
    } = event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_eq!(invite.host.relay_urls().count(), 0);
    assert!(invite.host.ip_addrs().count() > 0);
    let guest = super::start(
        root.join("guest/DataCampfire/Settings"),
        "Guest".into(),
        Some(invite.clone()),
        NetworkMode::LocalNetwork,
    );
    let Event::AdmissionRequested { id, .. } = event_matching(&host, |event| {
        matches!(event, Event::AdmissionRequested { .. })
    }) else {
        unreachable!()
    };
    host.commands
        .blocking_send(Command::AdmissionDecision { id, allow: true })
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    event_matching(
        &guest,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("Прямое соединение"))
        .unwrap();
    event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "Прямое соединение" && message.author == host_id),
    );
    let packet = campfire_audio::voice_codec::VoiceEncoder::new()
        .unwrap()
        .encode(
            campfire_audio::voice_codec::VoiceHeader {
                session: 100,
                sequence: 0,
            },
            &[0; campfire_audio::voice_codec::FRAME_SAMPLES],
        )
        .unwrap();
    join_fixture_voice(&[&host, &guest]);
    host.audio.blocking_send(packet.clone()).unwrap();
    let (author, received) = guest
        .audio_events
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(author, host_id);
    assert_eq!(received, packet);
    host.stop_and_wait().unwrap();
    drop(host);
    let host = super::start(
        root.join("host/DataCampfire/Settings"),
        "Host restarted".into(),
        Some(invite),
        NetworkMode::LocalNetwork,
    );
    let Event::Ready { own_id, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_eq!(own_id, host_id);
    super::admission_tests::members(&host, 2);
    super::admission_tests::members(&guest, 2);
    host.commands
        .blocking_send(text_command("После перезапуска по прежнему приглашению"))
        .unwrap();
    event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "После перезапуска по прежнему приглашению" && message.author == host_id),
    );
    guest.stop_and_wait().unwrap();
    host.stop_and_wait().unwrap();
    drop(guest);
    drop(host);
    assert!(root.starts_with(crate::storage::test_fixture_root()));
    std::fs::remove_dir_all(root).unwrap();
}

pub(crate) fn live_room_nickname_updates_the_authenticated_member_and_new_messages() {
    let root = crate::storage::test_fixture_root().join(format!("room-nickname-{}", random_id()));
    for profile in ["host", "guest"] {
        std::fs::create_dir_all(root.join(profile)).unwrap();
    }
    let host = start(root.join("host"), "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(root.join("guest"), "Guest".into(), Some(invite), true);
    let Event::Ready {
        own_id: guest_id, ..
    } = event_matching(&guest, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    guest
        .commands
        .blocking_send(Command::Presence(Presence {
            display_name: Some("  Игровой друг\n  ".into()),
            profile: crate::profile_presence::ProfilePresence {
                mode: crate::profile_presence::PresenceMode::Away,
                status: "Играю\n с друзьями 🔥".into(),
                activity: Some("Synthetic game".into()),
            },
            ..Default::default()
        }))
        .unwrap();
    let Event::Members(members) = event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.iter().any(|member| member.address.id.to_string() == guest_id && member.name == "Игровой друг")),
    ) else {
        unreachable!()
    };
    assert!(members.iter().any(|member| member.name == "Host"));
    let profile = &members
        .iter()
        .find(|member| member.address.id.to_string() == guest_id)
        .unwrap()
        .presence
        .profile;
    assert_eq!(profile.mode, crate::profile_presence::PresenceMode::Away);
    assert_eq!(profile.status, "Играю с друзьями 🔥");
    assert_eq!(profile.activity.as_deref(), Some("Synthetic game"));
    guest
        .commands
        .blocking_send(text_command("После смены ника"))
        .unwrap();
    let Event::Message(message) = event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "После смены ника"),
    ) else {
        unreachable!()
    };
    assert_eq!(message.name, "Игровой друг");
    assert_eq!(message.author, guest_id);
    guest
        .commands
        .blocking_send(Command::Presence(Presence {
            display_name: Some("Guest".into()),
            ..Default::default()
        }))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.iter().any(|member| member.address.id.to_string() == guest_id && member.name == "Guest")),
    );
    drop(guest);
    drop(host);
    std::thread::sleep(Duration::from_millis(100));
    std::fs::remove_dir_all(root).unwrap();
}

pub(crate) fn room_display_names_bound_unicode_and_ignore_control_characters() {
    assert_eq!(normalized_display_name(" \r\n\t "), None);
    let name = normalized_display_name(&"ё\n".repeat(90)).unwrap();
    assert_eq!(name.chars().count(), 40);
    assert!(!name.chars().any(char::is_control));
    let presence: Presence = serde_json::from_str(r#"{"voice":true}"#).unwrap();
    assert!(presence.display_name.is_none());
    assert!(
        serde_json::to_value(Presence::default())
            .unwrap()
            .get("display_name")
            .is_none()
    );
}

pub(crate) fn readable_member_address_preserves_room_wire_format() {
    let address = EndpointAddr::new(SecretKey::generate().public());
    let member = Member {
        structured_calls: true,
        name: "Test member".into(),
        address: address.clone(),
        presence: Presence::default(),
        contact: None,
    };
    let serialized = serde_json::to_value(member).unwrap();
    assert!(serialized.get("addr").is_some());
    assert!(serialized.get("address").is_none());
    let restored: Member = serde_json::from_value(serialized).unwrap();
    assert_eq!(restored.address, address);
    let mut legacy = serde_json::to_value(restored).unwrap();
    legacy.as_object_mut().unwrap().remove("structured_calls");
    let legacy: Member = serde_json::from_value(legacy).unwrap();
    assert!(!legacy.structured_calls);
}

pub(crate) fn sticker_reaches_a_second_peer_without_installing_the_pack() {
    let root =
        crate::storage::test_fixture_root().join(format!("sticker-room-test-{}", random_id()));
    let host_directory = root.join("host");
    let guest_directory = root.join("guest");
    std::fs::create_dir_all(&host_directory).unwrap();
    std::fs::create_dir_all(&guest_directory).unwrap();
    let host = start(host_directory, "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(guest_directory, "Guest".into(), Some(invite), true);
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    let sticker = crate::chat::media::sample_sticker();
    let fallback = crate::chat::media::legacy_fallback(&sticker);
    host.commands
        .blocking_send(Command::Text {
            id: crate::identifiers::random_id(),
            channel: crate::chat::channels::TextChannel::General,
            text: String::new(),
            media: Some(sticker.clone()),
            reply_to: None,
        })
        .unwrap();
    let Event::Message(received) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == fallback),
    ) else {
        unreachable!()
    };
    assert_eq!(received.media.as_ref(), Some(&sticker));
    let mut legacy = serde_json::to_value(received).unwrap();
    legacy.as_object_mut().unwrap().remove("media");
    let legacy = serde_json::from_value::<ChatMessage>(legacy).unwrap();
    assert_eq!(legacy.text, fallback);
    assert!(legacy.media.is_none());
}

pub(crate) fn oversized_message_does_not_disconnect_room() {
    let root =
        crate::storage::test_fixture_root().join(format!("oversized-message-test-{}", random_id()));
    let host_directory = root.join("host");
    let guest_directory = root.join("guest");
    std::fs::create_dir_all(&host_directory).unwrap();
    std::fs::create_dir_all(&guest_directory).unwrap();
    let host = start(host_directory, "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(guest_directory, "Guest".into(), Some(invite), true);
    event_matching(
        &guest,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("x".repeat(16_385)))
        .unwrap();
    event_matching(&host, |event| {
        matches!(event, Event::Status(Notice::MessageTooLong))
    });
    guest
        .commands
        .blocking_send(text_command("still connected"))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "still connected"),
    );
    host.commands
        .blocking_send(text_command("reply after rejection"))
        .unwrap();
    event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "reply after rejection"),
    );
}

pub(crate) fn a_reply_keeps_the_original_author_and_message_id_across_local_peers() {
    let root = crate::storage::test_fixture_root().join(format!("reply-room-test-{}", random_id()));
    let host_directory = root.join("host");
    let guest_directory = root.join("guest");
    std::fs::create_dir_all(&host_directory).unwrap();
    std::fs::create_dir_all(&guest_directory).unwrap();
    let host = start(host_directory, "Одинаковый ник".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(guest_directory, "Одинаковый ник".into(), Some(invite), true);
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("Первое сообщение"))
        .unwrap();
    let Event::Message(original) = event_matching(
        &guest,
        |event| matches!(event, Event::Message(message) if message.text == "Первое сообщение"),
    ) else {
        unreachable!()
    };
    let reference = crate::chat::replies::ReplyReference::new(&original.author, &original.id);
    assert!(reference.is_valid());
    let original_json = serde_json::to_value(&original).unwrap();
    assert!(original_json.get("reply_to").is_none());
    assert!(
        serde_json::from_value::<ChatMessage>(original_json.clone())
            .unwrap()
            .reply_to
            .is_none()
    );
    let mut malformed = original_json;
    malformed["reply_to"] = serde_json::json!({"author": 7, "message_id": []});
    assert!(
        serde_json::from_value::<ChatMessage>(malformed)
            .unwrap()
            .reply_to
            .is_none()
    );
    guest
        .commands
        .blocking_send(Command::Text {
            id: crate::identifiers::random_id(),
            channel: crate::chat::channels::TextChannel::General,
            text: "Ответ".into(),
            media: None,
            reply_to: Some(reference.clone()),
        })
        .unwrap();
    let Event::Message(reply) = event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.text == "Ответ"),
    ) else {
        unreachable!()
    };
    assert_ne!(original.author, reply.author);
    assert_eq!(original.name, reply.name);
    assert!(!reference.points_to(&reply.author, &original.id));
    assert_eq!(reply.reply_to, Some(reference));
}
#[track_caller]
pub(super) fn event_matching(handle: &RoomHandle, predicate: impl Fn(&Event) -> bool) -> Event {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "Expected room event did not arrive"
        );
        if let Ok(event) = handle.events.recv_timeout(Duration::from_millis(200))
            && predicate(&event)
        {
            return event;
        }
    }
}

pub(crate) async fn discarded_link_does_not_emit_room_events() {
    let host_key = SecretKey::generate();
    let host = loopback_endpoint_builder()
        .map(|builder| builder.secret_key(host_key.clone()))
        .unwrap()
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .unwrap();
    let guest = loopback_endpoint_builder().unwrap().bind().await.unwrap();
    let hello = |endpoint: &Endpoint, name: &str| Handshake {
        member: Member {
            structured_calls: true,
            name: name.into(),
            address: endpoint.addr(),
            presence: Presence::default(),
            contact: None,
        },
    };
    let (events, mut incoming) = mpsc::channel(8);
    let host_addr = host.addr();
    let addresses: Vec<_> = host_addr.ip_addrs().collect();
    assert_eq!(addresses.len(), 1);
    assert!(addresses[0].ip().is_loopback());
    let host_hello = hello(&host, "Host");
    let directory =
        crate::storage::test_fixture_root().join(format!("discarded-admission-{}", random_id()));
    std::fs::create_dir_all(directory.join("RoomAdmission")).unwrap();
    let invite = Invite::create(host.addr(), "l".repeat(43), &host_key).unwrap();
    crate::storage::save_json(
        &directory
            .join("RoomAdmission")
            .join(format!("{}.approved.json", invite.room_id())),
        &std::collections::BTreeSet::from([guest.id()]),
    )
    .unwrap();
    let admission = std::sync::Arc::new(
        super::admission::Admission::load(&directory, invite.clone(), host_key).unwrap(),
    );
    let handshake = tokio::spawn(async move {
        let connection = host.accept().await.unwrap().await.unwrap();
        establish_connection(connection, false, host_hello, events, admission)
            .await
            .unwrap();
    });
    let connection = guest.connect(host_addr, ALPN).await.unwrap();
    let (mut send_stream, mut receive_stream) = connection.open_bi().await.unwrap();
    let guest_hello = hello(&guest, "Guest");
    write_wire(
        &mut send_stream,
        &RoomMessage::SecureHello {
            chat_stream: false,
            admission_delegations: Vec::new(),
            access_decisions: Vec::new(),
            invitation: Box::new(invite),
            member: Box::new(guest_hello.member),
            permit: None,
            grant: None,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        read_wire(&mut receive_stream).await.unwrap(),
        RoomMessage::SecureHello { .. }
    ));
    let Some(InternalRoomEvent::Candidate {
        step: connections::LinkStep::Bootstrap(accepted),
        ..
    }) = incoming.recv().await
    else {
        panic!("Expected a pending connection");
    };
    write_wire(
        &mut send_stream,
        &RoomMessage::Presence(Presence::default()),
    )
    .await
    .unwrap();
    // This is what the roster does with a second link for an already active key.
    drop(accepted);
    handshake.await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), incoming.recv())
            .await
            .unwrap()
            .is_none()
    );
}

pub(crate) fn concurrent_guest_with_same_key_uses_one_roster_entry() {
    let root =
        crate::storage::test_fixture_root().join(format!("room-rejoin-test-{}", random_id()));
    let host_settings = root.join("host");
    let guest_settings = root.join("guest");
    std::fs::create_dir_all(&host_settings).unwrap();
    std::fs::create_dir_all(&guest_settings).unwrap();
    let host = start(host_settings, "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let first = start(
        guest_settings.clone(),
        "First guest".into(),
        Some(invite.clone()),
        true,
    );
    let Event::Ready { own_id, .. } =
        event_matching(&first, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    event_matching(
        &first,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    first
        .commands
        .blocking_send(text_command("first link"))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.author == own_id && message.text == "first link"),
    );
    let inspect =
        || super::discovery_tests::fixture_snapshot(&host, Duration::from_millis(500)).unwrap();
    let incoming_before_reconnect = inspect().incoming;
    let reconnecting = start(guest_settings, "Returning guest".into(), Some(invite), true);
    let Event::Ready {
        own_id: rejoining_id,
        ..
    } = event_matching(&reconnecting, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_eq!(rejoining_id, own_id);

    // The actor may keep or replace the old connection. Observe an overlapping
    // authenticated handshake before stopping the first instance.
    let overlap_deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = inspect();
        if snapshot.incoming > incoming_before_reconnect
            && snapshot
                .last_incoming
                .is_some_and(|incoming| incoming.phase() == "handshake-complete")
        {
            break;
        }
        assert!(
            std::time::Instant::now() < overlap_deadline,
            "No overlapping guest connection arrived"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    first.stop_and_wait().unwrap();
    event_matching(&host, |event| {
        let Event::Members(members) = event else {
            return false;
        };
        assert!(
            members.len() <= 2,
            "A duplicate guest appeared during reconnect"
        );
        members.iter().any(|member| {
            member.address.id.to_string() == own_id && member.name == "Returning guest"
        })
    });
    event_matching(
        &reconnecting,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    host.commands
        .blocking_send(text_command("host sees returning link"))
        .unwrap();
    event_matching(
        &reconnecting,
        |event| matches!(event, Event::Message(message) if message.text == "host sees returning link"),
    );
    reconnecting
        .commands
        .blocking_send(text_command("returning link"))
        .unwrap();
    event_matching(
        &host,
        |event| matches!(event, Event::Message(message) if message.author == own_id && message.text == "returning link"),
    );
}

pub(crate) fn room_friend_requests_presence_and_ringing() {
    let root =
        crate::storage::test_fixture_root().join(format!("room-social-test-{}", random_id()));
    let alice_directory = root.join("a");
    let bob_directory = root.join("b");
    std::fs::create_dir_all(&alice_directory).unwrap();
    std::fs::create_dir_all(&bob_directory).unwrap();
    let alice = start(alice_directory, "Alice".into(), None, true);
    let Event::Ready {
        invite,
        own_id: alice_id,
    } = event_matching(&alice, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let bob = start(bob_directory, "Bob".into(), Some(invite), true);
    let Event::Ready { own_id: bob_id, .. } =
        event_matching(&bob, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &alice,
        |event| matches!(event,Event::Members(members)if members.len()==2),
    );
    event_matching(
        &bob,
        |event| matches!(event,Event::Members(members)if members.len()==2),
    );
    let alice_contact = EndpointAddr::new(alice_id.parse().unwrap());
    let bob_contact = EndpointAddr::new(bob_id.parse().unwrap());
    alice.publish_contact(alice_contact.clone());
    bob.publish_contact(bob_contact.clone());
    event_matching(
        &alice,
        |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==bob_id&&member.contact.is_some())),
    );
    event_matching(
        &bob,
        |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==alice_id&&member.contact.is_some())),
    );
    let token = "a".repeat(43);
    alice
        .commands
        .blocking_send(Command::FriendRequest {
            peer: bob_id.clone(),
            profile: crate::contact_model::Friend {
                name: "Spoofed name".into(),
                address: alice_contact,
                room_peer: "spoof".into(),
                token: token.clone(),
            },
        })
        .unwrap();
    let Event::FriendRequest { peer, profile } =
        event_matching(&bob, |event| matches!(event, Event::FriendRequest { .. }))
    else {
        unreachable!()
    };
    assert_eq!(peer, alice_id);
    assert_eq!(profile.name, "Alice");
    assert_eq!(profile.room_peer, alice_id);
    bob.commands
        .blocking_send(Command::FriendAccepted {
            peer: alice_id.clone(),
            request_token: token.clone(),
            profile: crate::contact_model::Friend {
                name: "Spoofed".into(),
                address: bob_contact,
                room_peer: "spoof".into(),
                token: profile.token,
            },
        })
        .unwrap();
    let Event::FriendAccepted {
        peer,
        request_token,
        profile,
    } = event_matching(&alice, |event| {
        matches!(event, Event::FriendAccepted { .. })
    })
    else {
        unreachable!()
    };
    assert_eq!(peer, bob_id);
    assert_eq!(profile.name, "Bob");
    assert_eq!(profile.token, token);
    assert_eq!(request_token, token);
    alice
        .commands
        .blocking_send(Command::FriendCancelled {
            peer: bob_id.clone(),
            request_token: token.clone(),
        })
        .unwrap();
    let Event::FriendCancelled {
        peer,
        request_token,
    } = event_matching(&bob, |event| matches!(event, Event::FriendCancelled { .. }))
    else {
        unreachable!()
    };
    assert_eq!(peer, alice_id);
    assert_eq!(request_token, token);
    bob.commands
        .blocking_send(Command::FriendDeclined {
            peer: alice_id.clone(),
            request_token: token.clone(),
        })
        .unwrap();
    let Event::FriendDeclined {
        peer,
        request_token,
    } = event_matching(&alice, |event| {
        matches!(event, Event::FriendDeclined { .. })
    })
    else {
        unreachable!()
    };
    assert_eq!(peer, bob_id);
    assert_eq!(request_token, token);
    alice
        .commands
        .blocking_send(Command::FriendDecisionAck {
            peer: bob_id.clone(),
            request_token: token.clone(),
        })
        .unwrap();
    let Event::FriendDecisionAck {
        peer,
        request_token,
    } = event_matching(&bob, |event| {
        matches!(event, Event::FriendDecisionAck { .. })
    })
    else {
        unreachable!()
    };
    assert_eq!(peer, alice_id);
    assert_eq!(request_token, token);
    alice
        .commands
        .blocking_send(Command::Ring {
            channel: crate::voice_channels::VoiceChannel::Games,
            recipients: None,
            call_id: random_id(),
        })
        .unwrap();
    let Event::Ring {
        name,
        call_id,
        channel,
        ..
    } = event_matching(&bob, |event| matches!(event, Event::Ring { .. }))
    else {
        unreachable!()
    };
    assert_eq!(channel, crate::voice_channels::VoiceChannel::Games);
    assert_eq!(name, "Alice");
    let call_id = call_id.unwrap();
    let Event::OutgoingRoomCall {
        targets,
        call_id: outgoing_id,
    } = event_matching(&alice, |event| {
        matches!(event, Event::OutgoingRoomCall { .. })
    })
    else {
        unreachable!()
    };
    assert_eq!(outgoing_id, call_id);
    assert_eq!(targets.len(), 1);
    assert!(targets[0].structured_calls);
    bob.commands
        .blocking_send(Command::CallSignal {
            peer: alice_id.clone(),
            signal: CallSignal {
                call_id: call_id.clone(),
                outcome: CallOutcome::Declined,
            },
        })
        .unwrap();
    let Event::CallAnswered { peer, signal } =
        event_matching(&alice, |event| matches!(event, Event::CallAnswered { .. }))
    else {
        unreachable!()
    };
    assert_eq!(peer, bob_id);
    assert_eq!(signal.call_id, call_id);
    assert_eq!(signal.outcome, CallOutcome::Declined);
    bob.audio
        .select_channel(Some(crate::voice_channels::VoiceChannel::General));
    bob.commands
        .blocking_send(Command::Presence(Presence {
            voice: true,
            sharing: true,
            system_audio: true,
            ..Default::default()
        }))
        .unwrap();
    event_matching(
        &alice,
        |event| matches!(event,Event::Members(members)if members.iter().any(|member|member.address.id.to_string()==bob_id&&member.presence.voice&&member.presence.sharing&&member.presence.system_audio)),
    );
}

pub(crate) fn room_identity_persists_across_rejoins_and_is_independent_of_nickname() {
    let root =
        crate::storage::test_fixture_root().join(format!("room-identity-test-{}", random_id()));
    let host_settings = root.join("host");
    let guest_settings = root.join("guest");
    let fresh_settings = root.join("fresh");
    for settings in [&host_settings, &guest_settings, &fresh_settings] {
        std::fs::create_dir_all(settings).unwrap();
    }
    let host = start(host_settings, "Host".into(), None, true);
    let Event::Ready { invite, .. } =
        event_matching(&host, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    let guest = start(
        guest_settings.clone(),
        "Guest".into(),
        Some(invite.clone()),
        true,
    );
    let Event::Ready { own_id, .. } =
        event_matching(&guest, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    );
    let Event::ConnectionStatus(status) = event_matching(&host, |event| {
        matches!(event, Event::ConnectionStatus(status)
                if status.get(&own_id).is_some_and(|status| status.route == crate::connection_status::Route::Direct))
    }) else {
        unreachable!()
    };
    assert!(status[&own_id].round_trip.is_some());
    drop(guest);
    event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 1),
    );
    event_matching(
        &host,
        |event| matches!(event, Event::ConnectionStatus(status) if status.is_empty()),
    );
    let rejoined = start(guest_settings, "Renamed".into(), Some(invite), true);
    let Event::Ready {
        own_id: rejoined_id,
        ..
    } = event_matching(&rejoined, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_eq!(rejoined_id, own_id);
    let Event::Members(members) = event_matching(
        &host,
        |event| matches!(event, Event::Members(members) if members.len() == 2),
    ) else {
        unreachable!()
    };
    assert_eq!(
        members
            .iter()
            .filter(|member| member.address.id.to_string() == rejoined_id)
            .count(),
        1
    );
    assert!(members.iter().any(|member| {
        member.address.id.to_string() == rejoined_id && member.name == "Renamed"
    }));
    let fresh = start(fresh_settings, "Renamed".into(), None, true);
    let Event::Ready {
        own_id: fresh_id, ..
    } = event_matching(&fresh, |event| matches!(event, Event::Ready { .. }))
    else {
        unreachable!()
    };
    assert_ne!(fresh_id, rejoined_id);
}

pub(crate) fn eleven_peers_form_mesh_and_exchange_messages() {
    super::load_tests::run_mesh_scenario(11);
}

pub(crate) fn twenty_peers_form_mesh_and_exchange_messages() {
    super::load_tests::run_mesh_scenario(20);
}

pub(crate) fn room_can_shut_down_when_the_command_queue_has_no_capacity() -> anyhow::Result<()> {
    let fixture = crate::storage::test_fixture_root().join(format!("shutdown-{}", random_id()));
    std::fs::create_dir_all(&fixture)?;
    let room = super::start(fixture, "Host".into(), None, true);
    super::admission_tests::ready(&room);
    let _reserved = room
        .commands
        .try_reserve_many(room.commands.max_capacity())?;
    assert_eq!(room.commands.capacity(), 0);
    room.stop_and_wait()?;
    Ok(())
}

pub(crate) fn a_shared_udp_port_does_not_accept_an_invitation_for_a_different_room()
-> anyhow::Result<()> {
    use crate::mode::{EndpointMode, NetworkMode};
    use anyhow::{Context, ensure};

    let fixture = crate::storage::test_fixture_root().join(format!("room-port-{}", random_id()));
    let settings = fixture.join("host");
    std::fs::create_dir_all(&settings)?;
    let first = start(
        settings.clone(),
        "First".into(),
        None,
        NetworkMode::LocalNetwork,
    );
    let (old_invitation, _) = super::admission_tests::ready(&first);
    first.stop_and_wait()?;
    drop(first);

    let second = start(settings, "Second".into(), None, NetworkMode::LocalNetwork);
    let (current_invitation, _) = super::admission_tests::ready(&second);
    assert_eq!(old_invitation.host.id, current_invitation.host.id);
    assert_ne!(old_invitation.room_id(), current_invitation.room_id());
    let route = old_invitation
        .host
        .ip_addrs()
        .find(|address| {
            address.is_ipv4()
                && current_invitation
                    .host
                    .ip_addrs()
                    .any(|current| current == *address)
        })
        .copied()
        .context("The two rooms did not reuse the same IPv4 socket address")?;

    tokio::runtime::Runtime::new()?.block_on(async {
        let guest = EndpointMode::LocalNetwork.builder()?.bind().await?;
        let address = EndpointAddr::new(old_invitation.host.id).with_ip_addr(route);
        let result = tokio::time::timeout(Duration::from_secs(8), async {
            let connection = guest.connect(address, ALPN).await?;
            let (mut sending, _receiving) = connection.open_bi().await?;
            write_wire(
                &mut sending,
                &RoomMessage::SecureHello {
                    chat_stream: false,
                    admission_delegations: Vec::new(),
                    access_decisions: Vec::new(),
                    invitation: Box::new(old_invitation),
                    member: Box::new(Member {
                        structured_calls: true,
                        name: "Guest".into(),
                        address: guest.addr(),
                        presence: Presence::default(),
                        contact: None,
                    }),
                    permit: None,
                    grant: None,
                },
            )
            .await?;
            let closed = connection.closed().await;
            ensure!(
                matches!(closed, iroh::endpoint::ConnectionError::ApplicationClosed(reason)
                    if reason.error_code == 1u32.into() && reason.reason.as_ref() == b"room admission rejected")
            );
            Ok::<_, anyhow::Error>(())
        })
        .await;
        guest.close().await;
        result?
    })?;
    assert!(
        !second
            .events
            .try_iter()
            .any(|event| matches!(event, Event::Members(members) if members.len() > 1))
    );
    let guest_settings = fixture.join("guest");
    std::fs::create_dir_all(&guest_settings)?;
    let guest = start(
        guest_settings,
        "Guest".into(),
        Some(current_invitation),
        NetworkMode::LocalNetwork,
    );
    super::admission_tests::members(&second, 2);
    super::admission_tests::members(&guest, 2);
    guest.stop_and_wait()?;
    second.stop_and_wait()?;
    Ok(())
}

pub(crate) fn fifty_peers_form_mesh_and_exchange_messages() {
    super::load_tests::run_mesh_scenario(50);
}
