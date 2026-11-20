use super::{probe_build, probe_run_id, require_probe_profile};
use crate::{
    networking::room::{self, Event, Invite, RoomHandle},
    storage::{self, DataPaths},
};
use anyhow::{Context, Result, ensure};
use std::{
    fs, io,
    path::Path,
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

const STARTUP_TIME: Duration = Duration::from_secs(45);
const ROOM_LIFETIME: Duration = Duration::from_secs(15 * 60);

#[test]
#[ignore = "Opt-in Internet room for a paired voice probe; stops after 15 minutes"]
fn synthetic_voice_probe_host() -> Result<()> {
    let run = probe_run_id()?;
    let (revision, clean_build) = probe_build()?;
    let expected = std::env::var("CAMPFIRE_PROBE_REVISION").context("Expected host revision")?;
    ensure!(
        clean_build && revision == expected,
        "Voice probe host was not built from the requested clean revision"
    );
    require_probe_profile(&format!("voice-host-{run}"))?;

    let settings = DataPaths::initialize()?.settings;
    let diagnostics = settings.join("Diagnostics");
    fs::create_dir_all(&diagnostics)?;
    let ticket_path = diagnostics.join("voice-probe-host-ticket.json");
    let stop_path = diagnostics.join("voice-probe-host.stop");
    remove_generated_file(&ticket_path)?;
    remove_generated_file(&stop_path)?;

    let host = room::start_automatically_approved_fixture(
        settings,
        format!("CF probe {run} host"),
        None,
        false,
    );
    let served = serve_room(&host, &run, &revision, &ticket_path, &stop_path);
    let removed_ticket = remove_generated_file(&ticket_path);
    let stopped = host.stop_and_wait();
    let removed_stop = remove_generated_file(&stop_path);
    served.and(removed_ticket).and(stopped).and(removed_stop)
}

fn serve_room(
    host: &RoomHandle,
    run: &str,
    revision: &str,
    ticket_path: &Path,
    stop_path: &Path,
) -> Result<()> {
    let invite = wait_for_relay(host)?;
    let deadline = Instant::now() + ROOM_LIFETIME;
    let ticket = serde_json::json!({
        "run": run,
        "revision": revision,
        "last_invite": invite.encode()?,
        "expires_at": room::timestamp() + ROOM_LIFETIME.as_secs(),
    });
    storage::write_atomically(ticket_path, &serde_json::to_vec(&ticket)?)?;
    eprintln!("Voice probe host ready for run {run}");

    while !stop_path.is_file() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        if matches!(
            host.events
                .recv_timeout(remaining.min(Duration::from_millis(250))),
            Err(RecvTimeoutError::Disconnected)
        ) {
            anyhow::bail!("Voice probe host stopped while the room was open");
        }
    }
    Ok(())
}

fn wait_for_relay(host: &RoomHandle) -> Result<Invite> {
    let deadline = Instant::now() + STARTUP_TIME;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(
            !remaining.is_zero(),
            "Voice probe host has no relay address"
        );
        match host.events.recv_timeout(remaining) {
            Ok(Event::Ready { invite, .. } | Event::InvitationUpdated(invite))
                if invite.host.relay_urls().next().is_some() =>
            {
                return Ok(invite);
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {
                anyhow::bail!("Voice probe host has no relay address")
            }
            Err(RecvTimeoutError::Disconnected) => {
                anyhow::bail!("Voice probe host failed to start")
            }
        }
    }
}

fn remove_generated_file(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result.map_err(Into::into),
    }
}
