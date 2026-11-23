use super::{Command, Event, Fixture, Invite, RoomHandle};
use crate::media::voice_codec::{FRAME_SAMPLES, VoiceEncoder, VoiceHeader};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command as ProcessCommand, Stdio},
    time::{Duration, Instant},
};

const CHILD_TEST: &str = "networking::room::discovery_tests::process_restart::room_process_child";
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PeerState {
    process_id: u32,
    boot: u32,
    public_id: String,
    room_id: String,
    members: Vec<String>,
    voice_members: usize,
    messages: BTreeSet<String>,
    voice_rounds: BTreeSet<u64>,
    file_rounds: BTreeSet<u64>,
    unexpected_admissions: usize,
}

struct PeerProcess {
    child: Child,
}

impl PeerProcess {
    fn start(root: &Path, role: &str, boot: u32, guest_id: &str) -> Result<Self> {
        let child = ProcessCommand::new(std::env::current_exe()?)
            .args(["--exact", CHILD_TEST, "--ignored", "--nocapture"])
            .env("CAMPFIRE_ROOM_PROCESS_ROOT", root)
            .env("CAMPFIRE_ROOM_PROCESS_ROLE", role)
            .env("CAMPFIRE_ROOM_PROCESS_BOOT", boot.to_string())
            .env("CAMPFIRE_ROOM_PROCESS_GUEST", guest_id)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdin(Stdio::null())
            .stdout(File::create(
                root.join(format!("{role}-{boot}.stdout.log")),
            )?)
            .stderr(File::create(
                root.join(format!("{role}-{boot}.stderr.log")),
            )?)
            .spawn()?;
        Ok(Self { child })
    }

    fn wait_for_exit(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = self.child.try_wait()? {
                ensure!(status.success(), "Room child failed: {status}");
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "Room child did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for PeerProcess {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    crate::storage::write_atomically(path, &serde_json::to_vec(value)?)?;
    Ok(())
}

fn wait_state(root: &Path, role: &str, accepts: impl Fn(&PeerState) -> bool) -> Result<PeerState> {
    let deadline = Instant::now() + STEP_TIMEOUT;
    loop {
        let failure_path = root.join(format!("{role}-failure.txt"));
        if failure_path.exists() {
            anyhow::bail!("Room child {role}: {}", fs::read_to_string(failure_path)?);
        }
        if let Ok(bytes) = fs::read(root.join(format!("{role}-state.json")))
            && let Ok(state) = serde_json::from_slice::<PeerState>(&bytes)
        {
            ensure!(
                state.unexpected_admissions == 0,
                "Saved admission was not retained"
            );
            ensure!(
                state.members.iter().collect::<BTreeSet<_>>().len() == state.members.len(),
                "Duplicate member after process restart"
            );
            if accepts(&state) {
                return Ok(state);
            }
        }
        ensure!(
            Instant::now() < deadline,
            "Timed out waiting for {role} process state"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn payload(role: &str) -> Vec<u8> {
    let offset = if role == "host" { 7 } else { 93 };
    (0..8192)
        .map(|index| ((index * 31 + offset) % 251) as u8)
        .collect()
}

fn voice_packet(role: &str, round: u64) -> Result<bytes::Bytes> {
    Ok(VoiceEncoder::new()?.encode(
        VoiceHeader {
            session: if role == "host" { 701 } else { 702 },
            sequence: round,
        },
        &[0; FRAME_SAMPLES],
    )?)
}

#[test]
#[ignore = "Windows isolated process restart, chat/file/voice over local QUIC; no audio devices"]
fn native_process_restart_keeps_identity_and_recovers_chat_files_and_voice() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let fixture = Fixture::new();
    let host_settings = fixture.settings("host");
    let guest_settings = fixture.settings("guest");
    let guest_key = iroh::SecretKey::generate();
    let guest_id = guest_key.public().to_string();
    fs::write(guest_settings.join("identity.key"), guest_key.to_bytes())?;
    let mut first_host = PeerProcess::start(&fixture.root, "host", 1, &guest_id)?;
    let initial = wait_state(&fixture.root, "host", |state| !state.public_id.is_empty())?;
    let mut guest = PeerProcess::start(&fixture.root, "guest", 1, &guest_id)?;
    fs::write(fixture.root.join("round.txt"), "1")?;
    for (role, peer) in [("host", "guest"), ("guest", "host")] {
        wait_state(&fixture.root, role, |state| {
            state.members.len() == 2
                && state.messages.contains(&format!("{peer}/1"))
                && state.voice_rounds.contains(&1)
                && state.file_rounds.contains(&1)
        })?;
    }
    fs::write(fixture.root.join("stop-host"), [])?;
    first_host.wait_for_exit()?;
    let key_digest = Sha256::digest(fs::read(host_settings.join("identity.key"))?);
    wait_state(&fixture.root, "guest", |state| state.members.len() == 1)?;
    fs::remove_file(fixture.root.join("stop-host"))?;
    fs::write(fixture.root.join("round.txt"), "2")?;
    let mut restarted_host = PeerProcess::start(&fixture.root, "host", 2, &guest_id)?;
    let recovered = wait_state(&fixture.root, "host", |state| {
        state.boot == 2
            && state.members.len() == 2
            && state.messages.contains("guest/2")
            && state.voice_rounds.contains(&2)
            && state.file_rounds.contains(&2)
    })?;
    let surviving_guest = wait_state(&fixture.root, "guest", |state| {
        state.members.len() == 2
            && state.messages.contains("host/2")
            && state.voice_rounds.contains(&2)
            && state.file_rounds.contains(&2)
    })?;
    ensure!(initial.public_id == recovered.public_id && initial.room_id == recovered.room_id);
    ensure!(
        initial.process_id != recovered.process_id,
        "Host process was not restarted"
    );
    ensure!(
        surviving_guest.process_id == guest.child.id(),
        "Guest process changed"
    );
    let expected_members = BTreeSet::from([initial.public_id.clone(), guest_id.clone()]);
    ensure!(
        surviving_guest.public_id == guest_id,
        "Guest identity changed"
    );
    for state in [&recovered, &surviving_guest] {
        ensure!(state.members.iter().cloned().collect::<BTreeSet<_>>() == expected_members);
    }
    ensure!(key_digest == Sha256::digest(fs::read(host_settings.join("identity.key"))?));
    fs::write(fixture.root.join("stop-host"), [])?;
    fs::write(fixture.root.join("stop-guest"), [])?;
    restarted_host.wait_for_exit()?;
    guest.wait_for_exit()?;
    println!(
        "Real host process restart passed: same identity/room/key, surviving guest, two unique members, chat, SHA256-verified files and voice packets in both directions before/after; no WAN or audio-device claim"
    );
    Ok(())
}

#[test]
#[ignore = "Internal room process helper; invoke the parent restart test"]
fn room_process_child() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let root = PathBuf::from(std::env::var("CAMPFIRE_ROOM_PROCESS_ROOT")?).canonicalize()?;
    let allowed = crate::storage::DataPaths::initialize()?
        .settings
        .join("Diagnostics")
        .canonicalize()?;
    ensure!(
        root != allowed && root.starts_with(allowed),
        "Invalid child fixture directory"
    );
    let role = std::env::var("CAMPFIRE_ROOM_PROCESS_ROLE")?;
    ensure!(role == "host" || role == "guest", "Invalid child role");
    let boot = std::env::var("CAMPFIRE_ROOM_PROCESS_BOOT")?.parse::<u32>()?;
    ensure!(matches!(boot, 1 | 2), "Invalid boot generation");
    let expected_guest = std::env::var("CAMPFIRE_ROOM_PROCESS_GUEST")?;
    let result = start_child(&root, &role, boot, &expected_guest);
    if let Err(error) = &result {
        let _ = fs::write(
            root.join(format!("{role}-failure.txt")),
            format!("{error:#}"),
        );
    }
    result
}

fn start_child(root: &Path, role: &str, boot: u32, expected_guest: &str) -> Result<()> {
    let invitation_path = root.join("invitation.json");
    let invitation = if role == "host" && boot == 1 {
        None
    } else {
        Some(serde_json::from_slice::<Invite>(&fs::read(
            &invitation_path,
        )?)?)
    };
    let settings = root.join(role).join("DataCampfire/Settings");
    let handle = super::connect(&settings, role, invitation);
    let deadline = Instant::now() + STEP_TIMEOUT;
    let (invitation, public_id) = loop {
        ensure!(
            Instant::now() < deadline,
            "Child endpoint did not become ready"
        );
        match handle.events.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::Ready { invite, own_id }) => break (invite, own_id),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                anyhow::bail!("Child room service stopped");
            }
            _ => {}
        }
    };
    if role == "host" {
        write_json(&invitation_path, &invitation)?;
    }
    let mut state = PeerState {
        process_id: std::process::id(),
        boot,
        room_id: invitation.room_id(),
        public_id,
        ..Default::default()
    };
    let state_path = root.join(format!("{role}-state.json"));
    write_json(&state_path, &state)?;
    handle
        .audio
        .select_channel(Some(crate::voice_channels::VoiceChannel::General));
    let result = run_child(
        root,
        role,
        boot,
        expected_guest,
        &handle,
        &state_path,
        &mut state,
    );
    let stopped = handle.stop_and_wait();
    result?;
    stopped?;
    Ok(())
}

fn run_child(
    root: &Path,
    role: &str,
    boot: u32,
    expected_guest: &str,
    handle: &RoomHandle,
    state_path: &Path,
    state: &mut PeerState,
) -> Result<()> {
    let peer = if role == "host" { "guest" } else { "host" };
    let local_file = root.join(role).join("DataCampfire/generated.bin");
    fs::write(&local_file, payload(role))?;
    let expected_hash = Sha256::digest(payload(peer));
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut sent_round = 0;
    let mut last_voice = Instant::now() - Duration::from_secs(1);
    let mut downloads = BTreeMap::new();
    while !root.join(format!("stop-{role}")).exists() {
        ensure!(Instant::now() < deadline, "Child process fixture expired");
        for event in handle.events.try_iter() {
            match event {
                Event::AdmissionRequested { id, member } => {
                    if role == "host"
                        && boot == 1
                        && member.address.id.to_string() == expected_guest
                    {
                        handle
                            .commands
                            .blocking_send(Command::AdmissionDecision { id, allow: true })?;
                    } else {
                        state.unexpected_admissions += 1;
                    }
                }
                Event::Members(members) => {
                    state.voice_members = members
                        .iter()
                        .filter(|member| member.presence.voice)
                        .count();
                    state.members = members
                        .iter()
                        .map(|member| member.address.id.to_string())
                        .collect();
                }
                Event::Message(message) => {
                    let round = message
                        .text
                        .strip_prefix(&format!("{peer}/"))
                        .and_then(|value| value.parse::<u64>().ok())
                        .filter(|value| matches!(*value, 1 | 2));
                    if let Some(round) = round {
                        state.messages.insert(message.text.clone());
                        for attachment in message.files() {
                            if !state.file_rounds.contains(&round)
                                && !downloads.contains_key(&attachment.id)
                            {
                                downloads.insert(attachment.id.clone(), round);
                                handle.commands.blocking_send(Command::Download {
                                    peer: message.author.clone(),
                                    attachment: attachment.clone(),
                                })?;
                            }
                        }
                    }
                }
                Event::FileSaved { id, path } => {
                    if let Some(round) = downloads.remove(&id) {
                        ensure!(
                            path.canonicalize()?.starts_with(root),
                            "File left the private fixture"
                        );
                        ensure!(
                            Sha256::digest(fs::read(path)?) == expected_hash,
                            "Downloaded file hash changed"
                        );
                        state.file_rounds.insert(round);
                    }
                }
                _ => {}
            }
        }
        while let Ok((_, packet)) = handle.audio_events.try_recv() {
            if let Some(header) = VoiceHeader::parse(&packet)
                && matches!(header.sequence, 1 | 2)
            {
                ensure!(
                    packet == voice_packet(peer, header.sequence)?,
                    "Voice packet changed"
                );
                state.voice_rounds.insert(header.sequence);
            }
        }
        let round = fs::read_to_string(root.join("round.txt"))
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        if matches!(round, 1 | 2) && state.members.len() == 2 && state.voice_members == 2 {
            if sent_round != round {
                handle.commands.blocking_send(Command::OfferFiles {
                    clipboard_images: Vec::new(),
                    paths: vec![local_file.clone()],
                    channel: crate::chat::channels::TextChannel::General,
                    text: format!("{role}/{round}"),
                })?;
                sent_round = round;
            }
            if last_voice.elapsed() >= Duration::from_millis(100) {
                handle.audio.blocking_send(voice_packet(role, round)?)?;
                last_voice = Instant::now();
            }
        }
        write_json(state_path, state)?;
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
