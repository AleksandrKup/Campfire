use super::protocol::decode_signature;
use super::{Invite, normalized_display_name, timestamp};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use campfire_application::room::admission::AdmissionFailure;
use iroh::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_DELEGATION_LIFETIME: u64 = 7 * 24 * 60 * 60;

/// Only admission is delegated. Invitation renewal, access policy, and shared pins remain creator-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdmissionDelegation {
    version: u8,
    pub(crate) room: String,
    pub(crate) authority: PublicKey,
    pub(crate) member: PublicKey,
    pub(crate) generation: u64,
    pub(crate) permission_epoch: u64,
    pub(crate) may_admit: bool,
    pub(crate) issued_at: u64,
    pub(crate) expires_at: u64,
    pub(crate) name: String,
    signature: String,
}
impl AdmissionDelegation {
    pub fn organizer(&self) -> campfire_application::room::management::Organizer {
        campfire_application::room::management::Organizer {
            member: self.member.to_string(),
            name: self.name.clone(),
            may_admit: self.may_admit,
            expires_at: self.expires_at,
        }
    }

    fn signed_bytes(&self) -> Vec<u8> {
        let mut bytes = b"campfire/admission-delegation/1\0".to_vec();
        bytes.push(self.version);
        bytes.extend_from_slice(self.room.as_bytes());
        bytes.extend_from_slice(self.authority.as_bytes());
        bytes.extend_from_slice(self.member.as_bytes());
        bytes.extend_from_slice(&self.generation.to_be_bytes());
        bytes.extend_from_slice(&self.permission_epoch.to_be_bytes());
        bytes.push(u8::from(self.may_admit));
        bytes.extend_from_slice(&self.issued_at.to_be_bytes());
        bytes.extend_from_slice(&self.expires_at.to_be_bytes());
        bytes.extend_from_slice(&(self.name.len() as u16).to_be_bytes());
        bytes.extend_from_slice(self.name.as_bytes());
        bytes
    }
    pub(super) fn verify(&self, authority: PublicKey, room: &str) -> Result<()> {
        ensure!(
            self.version == 1
                && self.room == room
                && self.authority == authority
                && self.member != authority
                && self.generation > 0
                && self.permission_epoch > 0
                && self.issued_at > 0
                && self.issued_at <= timestamp().saturating_add(300)
                && self.expires_at > self.issued_at
                && self.expires_at - self.issued_at <= MAX_DELEGATION_LIFETIME
                && normalized_display_name(&self.name).as_deref() == Some(self.name.as_str())
                && self.signature.len() == 86,
            AdmissionFailure::InvalidPolicy
        );
        let signature =
            decode_signature(&self.signature).context(AdmissionFailure::InvalidPolicy)?;
        authority
            .verify(&self.signed_bytes(), &signature)
            .context(AdmissionFailure::InvalidPolicy)?;
        Ok(())
    }
    pub(super) fn active_at(&self, now: u64) -> bool {
        self.may_admit && self.issued_at <= now.saturating_add(300) && self.expires_at > now
    }
    pub(super) fn digest(&self) -> [u8; 32] {
        use sha2::Digest;
        sha2::Sha256::digest(self.signed_bytes()).into()
    }
}

#[derive(Serialize, Deserialize)]
struct StoredDelegations {
    version: u8,
    decisions: Vec<AdmissionDelegation>,
}

pub(super) struct Delegations {
    authority: PublicKey,
    room: String,
    private_call: bool,
    path: PathBuf,
    decisions: Mutex<BTreeMap<PublicKey, AdmissionDelegation>>,
}
impl Delegations {
    pub(super) fn load(settings: &Path, invitation: &Invite) -> Result<Self> {
        let room = invitation.room_id();
        let path = settings
            .join("RoomAdmission")
            .join(format!("{room}.delegates.json"));
        let mut decisions = BTreeMap::new();
        match std::fs::read(&path) {
            Ok(bytes) => {
                let stored: StoredDelegations =
                    serde_json::from_slice(&bytes).context(AdmissionFailure::LocalPolicyInvalid)?;
                super::admission::check_policy_version(stored.version, 1)?;
                ensure!(
                    invitation.private_call_members.is_none() || stored.decisions.is_empty(),
                    AdmissionFailure::PrivateCallDelegation
                );
                for decision in stored.decisions {
                    decision
                        .verify(invitation.host.id, &room)
                        .context(AdmissionFailure::LocalPolicyInvalid)?;
                    ensure!(
                        decisions.insert(decision.member, decision).is_none(),
                        AdmissionFailure::LocalPolicyInvalid
                    );
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context(AdmissionFailure::LocalPolicyUnreadable),
        }
        Ok(Self {
            authority: invitation.host.id,
            room,
            private_call: invitation.private_call_members.is_some(),
            path,
            decisions: Mutex::new(decisions),
        })
    }
    pub(super) fn all(&self) -> Vec<AdmissionDelegation> {
        self.decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .cloned()
            .collect()
    }
    pub(super) fn for_members(&self, members: &[PublicKey]) -> Vec<AdmissionDelegation> {
        let decisions = self
            .decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        members
            .iter()
            .filter_map(|member| decisions.get(member).cloned())
            .collect()
    }
    pub(super) fn decision(&self, member: PublicKey) -> Option<AdmissionDelegation> {
        self.decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&member)
            .cloned()
    }
    pub(super) fn active(&self, member: PublicKey) -> Option<AdmissionDelegation> {
        self.decision(member)
            .filter(|decision| decision.active_at(timestamp()))
    }
    pub(super) fn ensure_not_revoked(&self, certificate: &AdmissionDelegation) -> Result<()> {
        certificate.verify(self.authority, &self.room)?;
        ensure!(!self.private_call, AdmissionFailure::PrivateCallDelegation);
        let current = self
            .decision(certificate.member)
            .context(AdmissionFailure::AuthorityUnavailable)?;
        ensure!(
            current.may_admit
                && current.generation >= certificate.generation
                && current.permission_epoch == certificate.permission_epoch,
            AdmissionFailure::AuthorityRevoked
        );
        Ok(())
    }
    pub(super) fn ensure_current(&self, certificate: &AdmissionDelegation) -> Result<()> {
        self.ensure_not_revoked(certificate)?;
        ensure!(
            certificate.active_at(timestamp()) && self.active(certificate.member).is_some(),
            AdmissionFailure::AuthorityExpired
        );
        Ok(())
    }
    pub(super) fn apply_many(
        &self,
        incoming: Vec<AdmissionDelegation>,
    ) -> Result<Vec<AdmissionDelegation>> {
        ensure!(
            !self.private_call || incoming.is_empty(),
            AdmissionFailure::PrivateCallDelegation
        );
        ensure!(incoming.len() <= 64, AdmissionFailure::InvalidPolicy);
        for decision in &incoming {
            decision.verify(self.authority, &self.room)?;
        }
        let mut decisions = self
            .decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut updated = decisions.clone();
        let mut changed = Vec::new();
        for decision in incoming {
            if let Some(current) = updated.get(&decision.member) {
                if decision.generation < current.generation {
                    continue;
                }
                if decision.generation == current.generation {
                    ensure!(*current == decision, AdmissionFailure::InvalidPolicy);
                    continue;
                }
            }
            if let Some(current) = updated.get(&decision.member) {
                ensure!(
                    decision.permission_epoch >= current.permission_epoch
                        && (decision.may_admit == current.may_admit
                            || decision.permission_epoch > current.permission_epoch),
                    AdmissionFailure::InvalidPolicy
                );
            }
            updated.insert(decision.member, decision.clone());
            changed.push(decision);
        }
        if !changed.is_empty() {
            self.save_decisions(&updated)?;
            *decisions = updated;
        }
        Ok(changed)
    }
    fn save_decisions(&self, decisions: &BTreeMap<PublicKey, AdmissionDelegation>) -> Result<()> {
        write_delegation_file(&self.path, decisions.values().cloned().collect())
    }
    pub(super) fn set(
        &self,
        identity: &SecretKey,
        member: PublicKey,
        name: &str,
        may_admit: bool,
    ) -> Result<AdmissionDelegation> {
        ensure!(
            identity.public() == self.authority && !self.private_call && member != self.authority,
            AdmissionFailure::DelegationCreatorOnly
        );
        let mut decisions = self
            .decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !may_admit
            && let Some(current) = decisions.get(&member)
            && !current.may_admit
        {
            return Ok(current.clone());
        }
        let generation = decisions
            .get(&member)
            .map_or(0, |decision| decision.generation)
            .checked_add(1)
            .context(AdmissionFailure::InvalidPolicy)?;
        // Renewal preserves existing permits; a revoke/restore starts a new permission epoch.
        let permission_epoch = match decisions.get(&member) {
            Some(current) if current.may_admit == may_admit => current.permission_epoch,
            Some(current) => current
                .permission_epoch
                .checked_add(1)
                .context(AdmissionFailure::InvalidPolicy)?,
            None => 1,
        };
        let issued_at = timestamp();
        let mut decision = AdmissionDelegation {
            version: 1,
            room: self.room.clone(),
            authority: self.authority,
            member,
            generation,
            permission_epoch,
            may_admit,
            issued_at,
            expires_at: issued_at + MAX_DELEGATION_LIFETIME,
            name: normalized_display_name(name)
                .unwrap_or_else(|| member.to_string().chars().take(12).collect()),
            signature: String::new(),
        };
        decision.signature =
            URL_SAFE_NO_PAD.encode(identity.sign(&decision.signed_bytes()).to_bytes());
        decision.verify(self.authority, &self.room)?;
        let mut updated = decisions.clone();
        updated.insert(member, decision.clone());
        self.save_decisions(&updated)?;
        *decisions = updated;
        Ok(decision)
    }
}

mod profile_backup;
pub use profile_backup::export_profile_delegations;
pub(super) use profile_backup::merge_profile_delegations;
pub use profile_backup::validate_profile_delegations;
#[cfg(feature = "test-support")]
pub(crate) mod tests;

const CLOSE_CODE: u32 = 0xCF04;
const CLOSE_PREFIX: &[u8] = b"cf-admit1:";
const MAX_CLOSE_BYTES: usize = 900;
pub(super) fn close_revoked(
    connection: &iroh::endpoint::Connection,
    decision: &AdmissionDelegation,
) -> Result<()> {
    let mut reason = CLOSE_PREFIX.to_vec();
    reason.extend(serde_json::to_vec(decision)?);
    ensure!(
        reason.len() <= MAX_CLOSE_BYTES,
        AdmissionFailure::InvalidPolicy
    );
    connection.close(CLOSE_CODE.into(), &reason);
    Ok(())
}
pub(super) fn decision_from_close(
    connection: &iroh::endpoint::Connection,
) -> Option<AdmissionDelegation> {
    let iroh::endpoint::ConnectionError::ApplicationClosed(close) = connection.close_reason()?
    else {
        return None;
    };
    if close.error_code != CLOSE_CODE.into() || close.reason.len() > MAX_CLOSE_BYTES {
        return None;
    }
    serde_json::from_slice(close.reason.strip_prefix(CLOSE_PREFIX)?).ok()
}
pub(super) fn send(
    sender: tokio::sync::mpsc::Sender<super::RoomMessage>,
    decisions: Vec<AdmissionDelegation>,
) {
    tokio::spawn(async move {
        for batch in decisions.chunks(64) {
            if sender
                .send(super::RoomMessage::AdmissionDelegations(batch.to_vec()))
                .await
                .is_err()
            {
                break;
            }
        }
    });
}

pub(super) fn write_delegation_file(
    path: &std::path::Path,
    decisions: Vec<AdmissionDelegation>,
) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&StoredDelegations {
        version: 1,
        decisions,
    })?;
    std::fs::create_dir_all(
        path.parent()
            .context("missing delegation policy parent directory")?,
    )?;
    crate::storage::write_atomically(path, &bytes)
}
