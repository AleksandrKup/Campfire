//! An account can own many device signing keys but only one active endpoint.
//! Local staging is never authority to start. Only an authenticated release
//! can promote the file into a journal consumed under the instance lock.
mod snapshot;
pub(crate) use snapshot::{Continuation, can_receive, export, stage};

use crate::{
    profile_keys::{self, Identity},
    storage,
};
use anyhow::{Result, ensure};
use campfire_infrastructure::profile_backup::MAX_PROFILE_PLAINTEXT_BYTES;
use campfire_networking::identity::{PublicKey, SecretKey, peer_id};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
use zeroize::Zeroizing;

const AWAY: &str = "session-away.json";

#[derive(Serialize, Deserialize)]
struct Away {
    account: PublicKey,
    destination: PublicKey,
}

pub(crate) fn device_key(directory: &Path) -> Result<SecretKey> {
    let path = directory.join(profile_keys::DEVICE_KEY);
    if let Some(bytes) = profile_keys::read_secret_file(&path, 32)? {
        return Ok(SecretKey::from_bytes(bytes.as_slice().try_into()?));
    }
    let key = SecretKey::generate();
    profile_keys::write_secret_file(directory, &path, &*Zeroizing::new(key.to_bytes()))?;
    Ok(key)
}

pub(crate) fn account(directory: &Path) -> Result<Option<PublicKey>> {
    Ok(profile_keys::read_key(directory, Identity::Room)?
        .as_deref()
        .map(peer_id))
}

pub(crate) fn available(directory: &Path) -> Result<()> {
    for name in [
        profile_keys::SCHEDULED_PROFILE,
        profile_keys::PENDING_PROFILE,
        profile_keys::COMMITTED_HANDOFF,
    ] {
        ensure!(
            !directory.join(name).try_exists()?,
            "Profile change pending"
        );
    }
    Ok(())
}

pub(crate) fn is_away(directory: &Path) -> Result<bool> {
    let path = directory.join(AWAY);
    if !path.try_exists()? {
        return Ok(false);
    }
    let away: Away = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        Some(away.account) == account(directory)?,
        "Unexpected parked account"
    );
    Ok(true)
}

pub(crate) fn park(directory: &Path, destination: PublicKey) -> Result<()> {
    available(directory)?;
    ensure!(!is_away(directory)?, "Session already transferred");
    let account = account(directory)?.ok_or_else(|| anyhow::anyhow!("Profile unavailable"))?;
    storage::write_atomically(
        &directory.join(AWAY),
        &serde_json::to_vec(&Away {
            account,
            destination,
        })?,
    )
}

pub(crate) fn recover(directory: &Path) -> Result<()> {
    available(directory)?;
    ensure!(is_away(directory)?, "No suspended profile");
    fs::remove_file(directory.join(AWAY))?;
    Ok(())
}

pub(crate) fn discard_stage(directory: &Path) -> Result<()> {
    remove_if_present(&directory.join(profile_keys::STAGED_HANDOFF))
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn commit(directory: &Path) -> Result<()> {
    available(directory)?;
    fs::rename(
        directory.join(profile_keys::STAGED_HANDOFF),
        directory.join(profile_keys::COMMITTED_HANDOFF),
    )?;
    Ok(())
}

pub(crate) fn activate(directory: &Path) -> Result<()> {
    discard_stage(directory)?;
    let path = directory.join(profile_keys::COMMITTED_HANDOFF);
    let Some(bytes) = profile_keys::read_secret_file(&path, MAX_PROFILE_PLAINTEXT_BYTES as usize)?
    else {
        return Ok(());
    };
    ensure!(
        !directory
            .join(profile_keys::SCHEDULED_PROFILE)
            .try_exists()?
            && !directory.join(profile_keys::PENDING_PROFILE).try_exists()?,
        "Conflicting profile journals"
    );
    snapshot::install(directory, &bytes)?;
    remove_if_present(&directory.join(AWAY))?;
    fs::remove_file(path)?;
    Ok(())
}

pub(crate) fn take_resume(directory: &Path) -> Result<Option<Continuation>> {
    let path = directory.join(profile_keys::SESSION_RESUME);
    let Some(bytes) = profile_keys::read_secret_file(&path, MAX_PROFILE_PLAINTEXT_BYTES as usize)?
    else {
        return Ok(None);
    };
    // Consumed before opening a room. Never retry a microphone activation
    // on an unrelated future launch, including after a crash.
    fs::remove_file(path)?;
    snapshot::resume(directory, &bytes)
}

/// A suspended instance must not publish the account or probe its friends.
/// These ephemeral transport keys cannot join its saved rooms.
pub(crate) struct StandbyIdentities;
impl campfire_application::session::IdentityStore for StandbyIdentities {
    fn load_or_create(
        &self,
        _directory: &Path,
        _identity: Identity,
    ) -> std::result::Result<Zeroizing<[u8; 32]>, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Zeroizing::new(rand::random()))
    }
}
