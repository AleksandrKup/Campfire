use super::super::{DesktopRoomWorkspace, Platform, Settings, Setup};
use anyhow::{Context, Result, bail, ensure};
use campfire_application::{
    calls::{CallPhase, Event, Incoming, MissedReason, Request, Source},
    contacts::{self, Workspace as _},
    room::{
        RoomEvent, RoomInfo, RoomRequest, RoomWorkspace, VoiceChannel,
        layout::{self, TileKey},
    },
};
use campfire_infrastructure::{
    attachments::LocalAttachments, history::rooms::JsonRetentionSettings,
    profile_keys::PortableIdentityStore, storage::DataPaths,
};
use campfire_networking::mode::EndpointMode;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

struct Peer {
    workspace: DesktopRoomWorkspace,
    events: VecDeque<RoomEvent>,
    contacts: VecDeque<contacts::Event>,
    settings: PathBuf,
}

impl Peer {
    fn start(profile: &Path, name: &str, platform: Platform) -> Result<Self> {
        let paths = DataPaths::in_directory(profile)?;
        let mut settings = Settings {
            name: name.into(),
            ..Settings::default()
        };
        settings.notification_sounds.ringtone = false;
        let history = campfire_networking::history::start(paths.chats.clone());
        let files = LocalAttachments::new(paths.files.clone());
        let retention = Box::new(JsonRetentionSettings(paths.settings.clone()));
        let settings_directory = paths.settings.clone();
        let workspace = DesktopRoomWorkspace::start_worker(
            Setup {
                application_version: env!("CARGO_PKG_VERSION"),
                paths,
                settings,
                history,
                attachment_files: files,
                retention_settings: retention,
                updater: None,
                local_avatar: None,
                identity_store: Arc::new(PortableIdentityStore),
                platform,
            },
            EndpointMode::Loopback,
        )?;
        Ok(Self {
            workspace,
            events: VecDeque::new(),
            contacts: VecDeque::new(),
            settings: settings_directory,
        })
    }

    fn poll(&mut self) -> Result<()> {
        while let Some(event) = self.workspace.poll_contact_event() {
            if let contacts::Event::Managed(Err(error)) = event {
                bail!("friend fixture: {error:?}");
            }
            self.contacts.push_back(event);
        }
        while let Some(event) = self.workspace.poll() {
            match event {
                RoomEvent::OpenFailed(error) | RoomEvent::Closed(error) => {
                    bail!("room fixture: {error}")
                }
                RoomEvent::VoiceFailed { error, .. } => bail!("synthetic voice playback: {error}"),
                RoomEvent::Call(Event::Failed(error)) => bail!("call fixture: {error:?}"),
                event => self.events.push_back(event),
            }
        }
        Ok(())
    }
}

fn wait_for<T>(
    target: &mut Peer,
    other: &mut Peer,
    mut extract: impl FnMut(&RoomEvent) -> Option<T>,
) -> Result<T> {
    wait_until(target, other, |peer| {
        while let Some(event) = peer.events.pop_front() {
            if let Some(output) = extract(&event) {
                return Some(output);
            }
        }
        None
    })
}

fn wait_contact<T>(
    target: &mut Peer,
    other: &mut Peer,
    mut extract: impl FnMut(contacts::Event) -> Option<T>,
) -> Result<T> {
    wait_until(target, other, |peer| {
        while let Some(event) = peer.contacts.pop_front() {
            if let Some(output) = extract(event) {
                return Some(output);
            }
        }
        None
    })
}

fn wait_until<T>(
    target: &mut Peer,
    other: &mut Peer,
    mut extract: impl FnMut(&mut Peer) -> Option<T>,
) -> Result<T> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        target.poll()?;
        other.poll()?;
        if let Some(output) = extract(target) {
            return Ok(output);
        }
        ensure!(
            Instant::now() < deadline,
            "room workspace did not emit the expected event"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn create_peers(root: &Path, platform: Platform) -> Result<(Peer, Peer, RoomInfo)> {
    ensure!(std::env::var("CAMPFIRE_TEST_WORKSPACE_VOICE").as_deref() == Ok("1"));
    let alsa = std::env::var_os("ALSA_CONFIG_PATH").context("Provide a null ALSA configuration")?;
    ensure!(std::fs::read_to_string(alsa)?.trim() == "pcm.!default { type null }");
    let pulse_server =
        std::env::var("PULSE_SERVER").context("Disable PulseAudio for this fixture")?;
    ensure!(
        pulse_server.strip_prefix("unix:").is_some_and(|socket| {
            let path = Path::new(socket);
            path.is_absolute() && !path.exists()
        }),
        "PULSE_SERVER must point to a nonexistent absolute socket path"
    );
    let root = root.join(campfire_infrastructure::random_id());
    let mut host = Peer::start(&root.join("host"), "Call host", platform.clone())?;
    let mut guest = Peer::start(&root.join("guest"), "Call guest", platform.clone())?;
    host.workspace
        .open(RoomRequest::Create("Call fixture".into()))?;
    let room = wait_for(&mut host, &mut guest, opened)?;
    let invite = match &room.invitation {
        Some(invite) => invite.clone(),
        None => wait_for(&mut host, &mut guest, |event| match event {
            RoomEvent::Invitation(invitation) => Some(invitation.clone()),
            _ => None,
        })?,
    };
    guest.workspace.open(RoomRequest::Join(invite))?;
    let _ = wait_for(&mut guest, &mut host, opened)?;
    Ok((host, guest, room))
}

fn opened(event: &RoomEvent) -> Option<RoomInfo> {
    match event {
        RoomEvent::Opened { room, .. } => Some(room.clone()),
        _ => None,
    }
}

fn incoming(event: &RoomEvent) -> Option<Incoming> {
    match event {
        RoomEvent::Call(Event::Changed(snapshot)) => snapshot.incoming.clone(),
        _ => None,
    }
}

pub fn loopback_workspaces_cancel_accept_and_leave_room_calls(
    root: &Path,
    platform: Platform,
) -> Result<()> {
    let (mut host, mut guest, room) = create_peers(root, platform)?;
    let peer = wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::Members(members) => members
            .iter()
            .find(|member| !member.local)
            .map(|member| member.id.clone()),
        _ => None,
    })?;
    let ring = || Request::RingRoom {
        session: room.session_id,
        channel: VoiceChannel::General,
        recipients: Some([peer.clone()].into_iter().collect()),
        contacts: Default::default(),
    };

    // These two commands are queued before the UI can observe delivery. A late
    // structured delivery must still be cancelled at the other workspace.
    host.workspace.call(ring()).unwrap();
    host.workspace.call(Request::End).unwrap();
    let settling = Instant::now() + Duration::from_secs(2);
    let mut ringing = false;
    while Instant::now() < settling {
        host.poll()?;
        guest.poll()?;
        for event in guest.events.drain(..) {
            if let RoomEvent::Call(Event::Changed(snapshot)) = event {
                ringing = snapshot.incoming.is_some();
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    ensure!(!ringing, "a cancelled room invitation is still ringing");
    host.events.clear();

    host.workspace.call(ring()).unwrap();
    let call = wait_for(&mut guest, &mut host, incoming)?;
    assert_eq!(call.channel, VoiceChannel::General);
    guest
        .workspace
        .call(Request::Answer {
            invitation: call.invitation,
            accept: true,
        })
        .unwrap();
    wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel == Some(VoiceChannel::General) => Some(()),
        _ => None,
    })?;
    wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::Call(Event::Changed(snapshot))
            if snapshot
                .outgoing
                .iter()
                .any(|call| call.phase == CallPhase::Accepted) =>
        {
            Some(())
        }
        _ => None,
    })?;

    let tile = TileKey::Person(peer.clone());
    host.workspace
        .call(Request::Layout(layout::Request::Room {
            session: room.session_id,
            change: layout::Change::TogglePin {
                key: tile.clone(),
                visible: vec![tile.clone()],
            },
        }))
        .unwrap();
    wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::Call(Event::Layout(layout::Event::Room { session, layout }))
            if *session == room.session_id && layout.is_pinned(&tile) =>
        {
            Some(())
        }
        _ => None,
    })?;
    host.workspace
        .call(Request::Layout(layout::Request::SetStreamsOnly(true)))
        .unwrap();
    wait_for(&mut host, &mut guest, |event| {
        matches!(
            event,
            RoomEvent::Call(Event::Layout(layout::Event::StreamsOnly(true)))
        )
        .then_some(())
    })?;
    let saved = crate::profile_settings::load(&host.settings)?.value;
    assert!(saved.only_streams);
    assert!(
        saved
            .call_layouts
            .get(&room.id)
            .is_some_and(|layout| layout.is_pinned(&tile))
    );

    host.workspace.call(Request::End).unwrap();
    wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel.is_none() => Some(()),
        _ => None,
    })?;
    guest.workspace.call(Request::End).unwrap();
    wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel.is_none() => Some(()),
        _ => None,
    })?;
    host.workspace.open(RoomRequest::Saved(room.id.clone()))?;
    let reopened = wait_for(&mut host, &mut guest, opened)?;
    assert_eq!(reopened.id, room.id);
    assert_ne!(reopened.session_id, room.session_id);
    assert!(reopened.call_layout.is_pinned(&tile));
    Ok(())
}

pub fn loopback_workspaces_cancel_and_confirm_private_contact_calls(
    root: &Path,
    platform: Platform,
) -> Result<()> {
    let (mut host, mut guest, shared) = create_peers(root, platform)?;
    let peer = wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::Members(members) => members
            .iter()
            .find(|member| member.can_add_friend)
            .map(|member| member.id.clone()),
        _ => None,
    })?;
    host.workspace
        .try_contact_request(contacts::Request::Manage(
            contacts::ManagementRequest::Add {
                room_id: shared.id.clone(),
                peer,
            },
        ))
        .unwrap();
    let request = wait_contact(&mut guest, &mut host, |event| match event {
        contacts::Event::Management { requests, .. } => requests
            .into_iter()
            .find(|request| {
                request.direction == contacts::Direction::Incoming && request.peer_available
            })
            .map(|request| request.id),
        _ => None,
    })?;
    guest
        .workspace
        .try_contact_request(contacts::Request::Manage(
            contacts::ManagementRequest::Accept(request),
        ))
        .unwrap();
    let contact = wait_contact(&mut host, &mut guest, |event| match event {
        contacts::Event::Online {
            contact,
            online: true,
            ..
        } => Some(contact),
        _ => None,
    })?;
    let call_contact = || Request::CallContacts([contact].into_iter().collect());

    // The ordinary friend action must reuse the existing room, rather than
    // silently replacing it with the explicit private-call route below.
    host.events.clear();
    guest.events.clear();
    host.workspace.call(Request::CallFriend(contact))?;
    let shared_call = wait_for(&mut guest, &mut host, incoming)?;
    assert!(!shared_call.private_call);
    guest.workspace.call(Request::Answer {
        invitation: shared_call.invitation,
        accept: true,
    })?;
    wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel == Some(VoiceChannel::General) => {
            assert!(!state.muted, "the first call must use the unmuted default");
            Some(())
        }
        _ => None,
    })?;
    // Test a deliberate microphone choice across leaving voice, changing
    // channels and accepting a private call; muting is not the default.
    guest
        .workspace
        .voice(campfire_application::room::VoiceRequest::SetMuted(true))?;
    wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::VoiceChanged(state)
            if state.channel == Some(VoiceChannel::General) && state.muted =>
        {
            Some(())
        }
        _ => None,
    })?;
    wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::Call(Event::Changed(snapshot))
            if snapshot
                .outgoing
                .iter()
                .any(|call| call.phase == CallPhase::Accepted) =>
        {
            Some(())
        }
        _ => None,
    })?;
    host.workspace.call(Request::End)?;
    guest.workspace.call(Request::End)?;
    wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel.is_none() => Some(()),
        _ => None,
    })?;
    wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel.is_none() => {
            assert!(state.muted, "leaving a call must retain microphone mute");
            Some(())
        }
        _ => None,
    })?;
    guest
        .workspace
        .voice(campfire_application::room::VoiceRequest::Join(
            VoiceChannel::Games,
        ))?;
    wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel == Some(VoiceChannel::Games) => {
            assert!(state.muted, "changing voice channels must retain mute");
            Some(())
        }
        _ => None,
    })?;
    wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::Members(members)
            if members.iter().any(|member| {
                !member.local && member.voice_channel == Some(VoiceChannel::Games)
            }) =>
        {
            Some(())
        }
        RoomEvent::MemberActivity { peer: _, activity }
            if activity.channel == Some(VoiceChannel::Games) =>
        {
            Some(())
        }
        _ => None,
    })?;
    host.workspace.call(Request::CallFriend(contact))?;
    wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel == Some(VoiceChannel::Games) => Some(()),
        _ => None,
    })?;
    host.workspace.call(Request::End)?;
    guest.workspace.call(Request::End)?;
    wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel.is_none() => Some(()),
        _ => None,
    })?;
    wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::VoiceChanged(state) if state.channel.is_none() => Some(()),
        _ => None,
    })?;

    // Dispatch cancellation after the remote prompt exists. The contact actor
    // must deliver cancellation after the temporary room's owner has left it.
    host.workspace.call(call_contact()).unwrap();
    let cancelled = wait_for(&mut guest, &mut host, incoming)?;
    assert!(cancelled.private_call);
    host.workspace.call(Request::End).unwrap();
    wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::Call(Event::Changed(snapshot)) if snapshot.incoming.is_none() => Some(()),
        _ => None,
    })?;
    guest.workspace.call(Request::ReadMissed).unwrap();
    let missed = wait_for(&mut guest, &mut host, |event| match event {
        RoomEvent::Call(Event::Missed(calls)) => Some(calls.clone()),
        _ => None,
    })?;
    assert_eq!(missed.len(), 1);
    assert_eq!(missed[0].source, Source::Contact);
    assert_eq!(missed[0].reason, MissedReason::CallerEnded);
    wait_for(&mut host, &mut guest, |event| {
        matches!(event, RoomEvent::Left).then_some(())
    })?;
    guest
        .workspace
        .call(Request::Answer {
            invitation: cancelled.invitation,
            accept: true,
        })
        .unwrap();
    guest.events.clear();

    // With no current room, the ordinary action falls back to a private call.
    host.workspace.call(Request::CallFriend(contact)).unwrap();
    let call = wait_for(&mut guest, &mut host, incoming)?;
    assert!(call.private_call);
    assert_ne!(call.invitation, cancelled.invitation);
    let private = wait_for(&mut host, &mut guest, opened)?;
    assert!(private.private_call);
    assert_ne!(private.id, shared.id);
    assert!(private.invitation.is_none());
    guest
        .workspace
        .call(Request::Answer {
            invitation: call.invitation,
            accept: true,
        })
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut preparing = false;
    let mut opened_private = false;
    let mut joined = false;
    loop {
        host.poll()?;
        guest.poll()?;
        for event in guest.events.drain(..) {
            match event {
                RoomEvent::Call(Event::Changed(snapshot)) if snapshot.preparing => preparing = true,
                RoomEvent::Opened { room, .. } => {
                    assert!(preparing);
                    assert!(room.private_call);
                    assert_eq!(room.id, private.id);
                    assert!(room.invitation.is_none());
                    opened_private = true;
                }
                RoomEvent::VoiceChanged(state) if state.channel == Some(VoiceChannel::General) => {
                    assert!(opened_private);
                    assert!(state.muted);
                    joined = true;
                }
                _ => {}
            }
        }
        let accepted = host.events.drain(..).any(|event| {
            matches!(event,
            RoomEvent::Call(Event::Changed(snapshot))
                if snapshot.outgoing.iter().any(|call| call.phase == CallPhase::Accepted))
        });
        if accepted {
            ensure!(
                joined,
                "private call was confirmed before recipient voice playback was ready"
            );
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "private call acceptance was not delivered"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    guest.workspace.call(Request::End).unwrap();
    wait_for(&mut guest, &mut host, |event| {
        matches!(event, RoomEvent::Left).then_some(())
    })?;
    host.workspace.call(Request::End).unwrap();
    wait_for(&mut host, &mut guest, |event| {
        matches!(event, RoomEvent::Left).then_some(())
    })?;
    // No room remains. Both the saved gain and public fingerprints must still
    // be available for this established friend, without opening an audio device.
    let saved = crate::profile_settings::load(&host.settings)?.value;
    let room_peer = saved
        .friends
        .iter()
        .find(|friend| friend.address.id.as_bytes() == &contact)
        .context("saved friend")?
        .room_peer
        .clone();
    host.workspace
        .try_contact_request(contacts::Request::SetVoiceGain(
            campfire_application::voice::PeerGain {
                peer: room_peer.clone(),
                percent: 175,
            },
        ))?;
    let gain = wait_contact(&mut host, &mut guest, |event| match event {
        contacts::Event::VoiceGain(result) => Some(result),
        _ => None,
    })?;
    assert_eq!(gain.unwrap().percent, 175);
    assert_eq!(
        crate::profile_settings::load(&host.settings)?
            .value
            .voice_volumes
            .get(&room_peer),
        Some(&175)
    );
    host.workspace
        .profile_fingerprints(Some(room_peer.clone()))?;
    let keys = wait_for(&mut host, &mut guest, |event| match event {
        RoomEvent::ProfileFingerprints(keys) if keys.peer.as_ref() == Some(&room_peer) => {
            Some(keys.clone())
        }
        _ => None,
    })?;
    assert!(keys.room.is_some() && keys.contact.is_some());
    Ok(())
}
