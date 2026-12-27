use crate::{
    handoff,
    profile_settings::{self, Settings},
    room_workspace::{DesktopRoomWorkspace, Platform, Setup},
};
use anyhow::{Result, bail, ensure};
use campfire_application::{
    contacts::Workspace as _,
    profile::{
        backup::Workspace as _,
        handoff::{Event, Failure, Invitation, Request, Role},
    },
    room::{
        RoomEvent, RoomInfo, RoomRequest, RoomWorkspace, TextChannel, VoiceChannel, VoiceRequest,
    },
    session::{Identity, IdentityStore},
};
use campfire_infrastructure::{
    attachments::LocalAttachments,
    history::rooms::JsonRetentionSettings,
    profile_avatar::ProfileAvatar,
    profile_keys::{self, PortableIdentityStore},
    storage::DataPaths,
};
use campfire_networking::{
    contact_model::Friend,
    identity::{EndpointAddr, SecretKey, peer_id},
    mode::EndpointMode,
};
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
mod paired;
pub use paired::device_handoff_pair;

type Client = DesktopRoomWorkspace;

fn paths(root: &Path, name: &str) -> Result<DataPaths> {
    let paths = DataPaths::in_directory(&root.join(name))?;
    let mut settings = Settings {
        name: name.into(),
        input_device: format!("{name}-microphone"),
        ..Default::default()
    };
    settings.notification_sounds.ringtone = false;
    profile_settings::save(&paths.settings, &settings)?;
    Ok(paths)
}

fn start(paths: &DataPaths, platform: &Platform) -> Result<Client> {
    start_in_mode(paths, platform, EndpointMode::Loopback)
}

fn start_in_mode(paths: &DataPaths, platform: &Platform, mode: EndpointMode) -> Result<Client> {
    let settings = profile_settings::open_on_startup(&paths.settings)?.0.value;
    let history = campfire_networking::history::start(paths.chats.clone());
    let attachments = LocalAttachments::new(paths.files.clone());
    let retention = Box::new(JsonRetentionSettings(paths.settings.clone()));
    let workspace = Client::start_worker(
        Setup {
            application_version: env!("CARGO_PKG_VERSION"),
            paths: paths.clone(),
            settings,
            history,
            attachment_files: attachments,
            retention_settings: retention,
            updater: None,
            local_avatar: None,
            identity_store: Arc::new(PortableIdentityStore),
            platform: platform.clone(),
        },
        mode,
    )?;
    Ok(workspace)
}

fn wait<T>(label: &str, mut poll: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let limit = Instant::now() + Duration::from_secs(22);
    loop {
        if let Some(value) = poll()? {
            return Ok(value);
        }
        ensure!(Instant::now() < limit, "Timeout: {label}");
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn room<T>(
    client: &mut Client,
    label: &str,
    mut inspect: impl FnMut(&RoomEvent) -> Option<T>,
) -> Result<T> {
    wait(label, || {
        while client.poll_contact_event().is_some() {}
        while let Some(event) = client.poll() {
            match event {
                RoomEvent::OpenFailed(error)
                | RoomEvent::Closed(error)
                | RoomEvent::SendFailed(error)
                | RoomEvent::VoiceFailed { error, .. } => bail!("{label}: {error}"),
                _ => {}
            }
            if let Some(value) = inspect(&event) {
                return Ok(Some(value));
            }
        }
        Ok(None)
    })
}

fn opened(client: &mut Client) -> Result<RoomInfo> {
    room(client, "open room", |event| match event {
        RoomEvent::Opened { room, .. } => Some(room.clone()),
        _ => None,
    })
}

fn member(client: &mut Client, voice: bool, label: &str) -> Result<String> {
    room(client, label, |event| remote_participant(event, voice))
}

fn remote_participant(event: &RoomEvent, voice: bool) -> Option<String> {
    match event {
        RoomEvent::Members(members) if members.len() == 2 => members
            .iter()
            .find(|member| {
                !member.local && (!voice || member.voice_channel == Some(VoiceChannel::Games))
            })
            .map(|member| member.id.clone()),
        // Joining voice normally updates just the remote participant,
        // without rebuilding the entire roster.
        RoomEvent::MemberActivity { peer, activity }
            if voice && activity.channel == Some(VoiceChannel::Games) =>
        {
            Some(peer.clone())
        }
        _ => None,
    }
}

fn check_muted(client: &mut Client, label: &str) -> Result<()> {
    let muted = room(client, label, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel == Some(VoiceChannel::Games) => {
            Some(state.muted)
        }
        _ => None,
    })?;
    ensure!(muted, "{label}: microphone was enabled");
    Ok(())
}

fn check_restored_session(
    client: &mut Client,
    witness: &mut Client,
    account: &str,
    voice: bool,
    label: &str,
) -> Result<()> {
    // Intentionally submit at Opened, before waiting for a peer or a voice
    // update. Both sides of the P2P handshake need not finish at once.
    let proof = campfire_infrastructure::random_id();
    client.send(TextChannel::General, proof.clone(), None, None)?;
    if voice {
        check_muted(client, label)?;
    }
    let mut participant = None;
    let mut author = None;
    room(witness, label, |event| {
        if let Some(id) = remote_participant(event, voice) {
            participant = Some(id);
        }
        if let RoomEvent::Message(message) = event
            && !message.own
            && message.text == proof
        {
            author = Some(message.author_id.clone());
        }
        (participant.is_some() && author.is_some()).then_some(())
    })
    .map_err(|error| {
        anyhow::anyhow!(
            "{error}; peer seen = {}, message received = {}",
            participant.is_some(),
            author.is_some()
        )
    })?;
    ensure!(
        participant.as_deref() == Some(account) && author.as_deref() == Some(account),
        "Unexpected identity after handoff"
    );
    let reply = campfire_infrastructure::random_id();
    witness.send(TextChannel::General, reply.clone(), None, None)?;
    let mut echoed = false;
    room(
        witness,
        "local echo before draft acknowledgement",
        |event| {
            match event {
                RoomEvent::Message(message) if message.own && message.text == reply => {
                    echoed = true;
                }
                RoomEvent::SendAccepted => {
                    assert!(echoed, "a queued command must not clear the draft");
                    return Some(());
                }
                _ => {}
            }
            None
        },
    )?;
    room(
        client,
        "reply to transferred profile",
        |event| match event {
            RoomEvent::Message(message) if !message.own && message.text == reply => Some(()),
            _ => None,
        },
    )
}

fn transfer_event(client: &mut Client, label: &str) -> Result<Event> {
    wait(label, || {
        while client.poll_contact_event().is_some() {}
        while let Some(event) = client.poll() {
            if let RoomEvent::OpenFailed(error)
            | RoomEvent::Closed(error)
            | RoomEvent::VoiceFailed { error, .. } = event
            {
                bail!("{label}: {error}");
            }
        }
        Ok(client.poll_handoff())
    })
}

fn offer(client: &mut Client) -> Result<Invitation> {
    for _ in 0..50 {
        client.request_handoff(Request::Offer)?;
        match transfer_event(client, "offer")? {
            Event::Offered(code) => return Ok(code),
            Event::Failed(Failure::NotReady) => std::thread::sleep(Duration::from_millis(40)),
            Event::Failed(error) => bail!("Offer error: {error:?}"),
            _ => bail!("Missing invitation"),
        }
    }
    bail!("Endpoint not ready")
}

fn compare(client: &mut Client, role: Role) -> Result<(u64, String)> {
    match transfer_event(client, "authenticate devices")? {
        Event::Compare {
            transaction,
            code,
            role: actual,
        } if role == actual => Ok((transaction, code)),
        Event::Failed(error) => bail!("{role:?} authentication: {error:?}"),
        _ => bail!("Unexpected comparison"),
    }
}

fn restart(client: &mut Client) -> Result<()> {
    loop {
        match transfer_event(client, "commit")? {
            Event::Restart => return Ok(()),
            Event::Transferring => {}
            Event::Failed(error) => bail!("Commit: {error:?}"),
            _ => bail!("Unexpected event"),
        }
    }
}

fn reject_unusable_invitations(receiver: &mut Client, valid: &Invitation) -> Result<()> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    let mut encoded =
        URL_SAFE_NO_PAD.decode(valid.expose().strip_prefix("campfire-device:").unwrap())?;
    let mut description: serde_json::Value = serde_json::from_slice(&encoded[32..])?;
    description["expires_at"] = 1.into();
    encoded.truncate(32);
    serde_json::to_writer(&mut encoded, &description)?;
    let expired = Invitation::from_input(format!(
        "campfire-device:{}",
        URL_SAFE_NO_PAD.encode(&encoded)
    ));
    for (ticket, expected) in [
        (expired, Failure::Expired),
        (
            Invitation::from_input("campfire:fixture".into()),
            Failure::InvalidInvitation,
        ),
    ] {
        receiver.request_handoff(Request::Connect(ticket))?;
        ensure!(
            matches!(transfer_event(receiver,"invalid link")?,Event::Failed(error) if error==expected)
        );
    }
    Ok(())
}

fn move_session(mut sender: Client, mut receiver: Client, cancel_first: bool) -> Result<()> {
    if cancel_first {
        let ticket = offer(&mut sender)?;
        reject_unusable_invitations(&mut receiver, &ticket)?;
        receiver.request_handoff(Request::Connect(ticket))?;
        let (old, _) = compare(&mut sender, Role::Send)?;
        let _ = compare(&mut receiver, Role::Receive)?;
        sender.request_handoff(Request::Cancel)?;
        receiver.request_handoff(Request::Cancel)?;
        std::thread::sleep(Duration::from_millis(250));
        ensure!(
            !sender
                .session_restart()
                .load(std::sync::atomic::Ordering::Acquire)
        );
        sender.request_handoff(Request::Confirm {
            transaction: old,
            allow_microphone: true,
        })?;
    }
    let code = offer(&mut sender)?;
    ensure!(!format!("{code:?}").contains(code.expose()));
    receiver.request_handoff(Request::Connect(code))?;
    let (receiver_id, remote) = compare(&mut receiver, Role::Receive)?;
    let (sender_id, local) = compare(&mut sender, Role::Send)?;
    ensure!(remote == local && local.len() == 7);
    receiver.request_handoff(Request::Confirm {
        transaction: receiver_id,
        allow_microphone: false,
    })?;
    sender.request_handoff(Request::Confirm {
        transaction: sender_id.wrapping_add(1),
        allow_microphone: false,
    })?;
    std::thread::sleep(Duration::from_millis(220));
    ensure!(
        receiver.poll_handoff().is_none(),
        "Stale or one-sided confirmation transferred the account"
    );
    sender.request_handoff(Request::Confirm {
        transaction: sender_id,
        allow_microphone: false,
    })?;
    restart(&mut sender)?;
    restart(&mut receiver)?;
    Ok(())
}

fn join_new_room(host: &mut Client, guest: &mut Client, name: &str) -> Result<RoomInfo> {
    host.open(RoomRequest::Create(name.into()))?;
    let info = opened(host)?;
    let invite = if let Some(value) = info.invitation.clone() {
        value
    } else {
        room(host, "invitation", |event| match event {
            RoomEvent::Invitation(value) => Some(value.clone()),
            _ => None,
        })?
    };
    guest.open(RoomRequest::Join(invite))?;
    ensure!(opened(guest)?.id == info.id);
    Ok(info)
}

pub fn switching_rooms_finishes_the_previous_rooms_deletion(
    root: &Path,
    platform: Platform,
) -> Result<()> {
    use campfire_application::chat::room_actions::{ChatAction, MessageTarget};
    let root = root.join(campfire_infrastructure::random_id());
    let mut host = start(&paths(&root, "host")?, &platform)?;
    let mut guest = start(&paths(&root, "guest")?, &platform)?;
    let initial = join_new_room(&mut host, &mut guest, "Initial room")?;
    member(&mut host, false, "guest joined")?;
    member(&mut guest, false, "host joined")?;
    host.send(TextChannel::General, "initial".into(), None, None)?;
    let key = room(&mut host, "local row", |event| match event {
        RoomEvent::Message(row) if row.own && row.text == "initial" => {
            Some(MessageTarget::from(row))
        }
        _ => None,
    })?;
    room(&mut guest, "remote row", |event| match event {
        RoomEvent::Message(row) if key.matches(row) => Some(()),
        _ => None,
    })?;
    // Deliberately queue both intents without waiting for the disk response.
    host.chat_action(ChatAction::Delete(key.clone()))
        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    host.open(RoomRequest::Create("Next room".into()))?;
    let next = opened(&mut host)?;
    ensure!(next.id != initial.id);
    let deleted = room(
        &mut guest,
        "deletion from the previous room",
        |event| match event {
            RoomEvent::MessageChanged(row) if key.matches(row) => {
                Some(row.deleted && row.text.is_empty())
            }
            _ => None,
        },
    )?;
    ensure!(deleted);
    Ok(())
}

pub fn device_handoff_round_trip(root: &Path, platform: Platform, voice: bool) -> Result<()> {
    if voice {
        ensure!(std::env::var("CAMPFIRE_TEST_WORKSPACE_VOICE").as_deref() == Ok("1"));
        ensure!(
            fs::read_to_string(std::env::var("ALSA_CONFIG_PATH")?)?.trim()
                == "pcm.!default { type null }"
        );
        ensure!(
            std::env::var("PULSE_SERVER")?
                .strip_prefix("unix:")
                .is_some_and(
                    |socket| Path::new(socket).is_absolute() && !Path::new(socket).exists()
                )
        );
    }
    let root = root.join(campfire_infrastructure::random_id());
    let host_paths = paths(&root, "host")?;
    let original = paths(&root, "original")?;
    let laptop = paths(&root, "laptop")?;
    let mut host = start(&host_paths, &platform)?;
    let mut guest = start(&original, &platform)?;
    let laptop_client = start(&laptop, &platform)?;
    let info = join_new_room(&mut host, &mut guest, "Transfer room")?;
    let account = member(&mut host, false, "guest on initial connection")?;
    let owner = member(&mut guest, false, "initial host")?;
    if voice {
        guest.voice(VoiceRequest::SetMuted(true))?;
        guest.voice(VoiceRequest::Join(VoiceChannel::Games))?;
        check_muted(&mut guest, "before handoff")?;
        ensure!(member(&mut host, true, "initial voice join")? == account);
    }
    let contacts = profile_keys::read_key(&original.settings, Identity::Contacts)?.unwrap();
    let local_device = handoff::device_key(&original.settings)?.public();
    let remote_device = handoff::device_key(&laptop.settings)?.public();
    ensure!(local_device != remote_device);
    move_session(guest, laptop_client, true)?;
    ensure!(handoff::is_away(&original.settings)?);
    let parked = start(&original, &platform)?;
    ensure!(parked.session_away());
    let mut next = start(&laptop, &platform)?;
    ensure!(opened(&mut next)?.id == info.id);
    check_restored_session(&mut next, &mut host, &account, voice, "first handoff")?;
    ensure!(handoff::account(&laptop.settings)?.unwrap().to_string() == account);
    ensure!(
        profile_keys::read_key(&laptop.settings, Identity::Contacts)?.as_deref()
            == Some(&*contacts)
    );
    let moved = profile_settings::load(&laptop.settings)?.value;
    ensure!(moved.name == "original" && moved.input_device == "laptop-microphone");
    ensure!(handoff::device_key(&laptop.settings)?.public() == remote_device);
    ensure!(!laptop.settings.join(profile_keys::SESSION_RESUME).exists());
    move_session(next, parked, false)?;
    let mut returned = start(&original, &platform)?;
    ensure!(!returned.session_away() && handoff::is_away(&laptop.settings)?);
    ensure!(opened(&mut returned)?.id == info.id);
    check_restored_session(&mut returned, &mut host, &account, voice, "reverse handoff")?;
    ensure!(
        profile_settings::load(&original.settings)?
            .value
            .input_device
            == "original-microphone"
    );
    ensure!(handoff::device_key(&original.settings)?.public() == local_device);
    ensure!(
        !original.settings.join("Recovery").exists(),
        "Duplicate recovery on return"
    );
    if !voice {
        // Moving the creator must not fork a new room or lose their rights.
        let destination = paths(&root, "second-host")?;
        move_session(host, start(&destination, &platform)?, false)?;
        let mut moved_host = start(&destination, &platform)?;
        let restored = opened(&mut moved_host)?;
        ensure!(restored.id == info.id && restored.can_manage_shared_pins);
        check_restored_session(
            &mut moved_host,
            &mut returned,
            &owner,
            false,
            "creator handoff",
        )?;
    }
    Ok(())
}

pub fn device_handoff_journal(root: &Path) -> Result<()> {
    let root = root.join(campfire_infrastructure::random_id());
    let sender = paths(&root, "source")?;
    let receiver = paths(&root, "target")?;
    for directory in [&sender.settings, &receiver.settings] {
        for identity in [Identity::Room, Identity::Contacts] {
            PortableIdentityStore
                .load_or_create(directory, identity)
                .map_err(|error| anyhow::anyhow!("{error}"))?;
        }
    }
    let owner = handoff::account(&sender.settings)?.unwrap();
    let prior = handoff::account(&receiver.settings)?;
    let source = handoff::device_key(&sender.settings)?.public();
    let target = handoff::device_key(&receiver.settings)?.public();
    #[cfg(windows)]
    {
        profile_keys::set_enabled(&receiver.settings, true)?;
        ensure!(profile_keys::enabled(&receiver.settings)?);
        ensure!(handoff::device_key(&receiver.settings)?.public() == target);
    }
    let mut account = profile_settings::load(&sender.settings)?.value;
    let friend = SecretKey::generate().public();
    let friend_id = friend.to_string();
    account.voice_volumes.insert(friend_id.clone(), 172);
    account.friends.push(Friend {
        name: "Friend".into(),
        address: EndpointAddr::new(friend),
        room_peer: friend_id.clone(),
        token: "fixture".into(),
    });
    account.avatar = Some(ProfileAvatar::import(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/Campfire.png"),
    )?);
    account.drafts.remember("unrelated", "local draft");
    account.extra.insert("only_at_source".into(), true.into());
    let local = profile_settings::load(&receiver.settings)?.value;
    let snapshot = || handoff::export(&sender, &account, target, None, &[]);
    ensure!(
        handoff::stage(
            &receiver.settings,
            &account,
            snapshot()?,
            source,
            owner,
            false
        ) == Err(Failure::DifferentProfile)
    );
    ensure!(
        handoff::stage(
            &receiver.settings,
            &local,
            snapshot()?,
            target,
            owner,
            false
        ) == Err(Failure::InvalidProfile)
    );
    ensure!(
        handoff::stage(
            &receiver.settings,
            &local,
            snapshot()?,
            source,
            friend,
            false
        ) == Err(Failure::InvalidProfile)
    );
    let packet = snapshot()?;
    ensure!(!std::str::from_utf8(&packet)?.contains("local draft"));
    ensure!(!std::str::from_utf8(&packet)?.contains("source-microphone"));
    handoff::stage(&receiver.settings, &local, packet, source, owner, false).unwrap();
    profile_settings::open_on_startup(&receiver.settings)?;
    ensure!(
        handoff::account(&receiver.settings)? == prior,
        "Staging alone activated the profile"
    );
    ensure!(
        !receiver
            .settings
            .join(profile_keys::STAGED_HANDOFF)
            .exists()
    );
    handoff::stage(
        &receiver.settings,
        &local,
        snapshot()?,
        source,
        owner,
        false,
    )
    .unwrap();
    handoff::park(&sender.settings, target)?;
    handoff::commit(&receiver.settings)?;
    ensure!(handoff::is_away(&sender.settings)?);
    let loaded = profile_settings::open_on_startup(&receiver.settings)?
        .0
        .value;
    ensure!(loaded.avatar == account.avatar && loaded.voice_volumes.get(&friend_id) == Some(&172));
    ensure!(loaded.friends.len() == 1 && loaded.friends[0].address.id == friend);
    ensure!(
        !loaded.extra.contains_key("only_at_source") && loaded.input_device == "target-microphone"
    );
    ensure!(handoff::account(&receiver.settings)? == Some(owner));
    #[cfg(windows)]
    ensure!(profile_keys::enabled(&receiver.settings)?);
    ensure!(handoff::device_key(&receiver.settings)?.public() == target);
    ensure!(
        profile_keys::read_key(&receiver.settings, Identity::Room)?
            .as_deref()
            .map(peer_id)
            == Some(owner)
    );
    handoff::recover(&sender.settings)?;
    ensure!(!handoff::is_away(&sender.settings)?);
    Ok(())
}
