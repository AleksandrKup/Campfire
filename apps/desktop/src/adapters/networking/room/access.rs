use super::{Invite, normalized_display_name, timestamp};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{
    PublicKey, SecretKey, Signature,
    endpoint::{Connection, ConnectionError},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

const CLOSE_CODE: u32 = 0xcf03;
const CLOSE_PREFIX: &[u8] = b"cf-access1:";
const MAX_CLOSE_BYTES: usize = 900;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AccessDecision {
    version: u8,
    room: String,
    authority: PublicKey,
    pub(crate) member: PublicKey,
    pub(crate) generation: u64,
    pub(crate) revoked: bool,
    pub(crate) issued_at: u64,
    pub(crate) name: String,
    signature: String,
}
impl AccessDecision {
    fn signed_bytes(&self) -> Vec<u8> {
        let mut bytes = b"campfire/member-access/1\0".to_vec();
        bytes.push(self.version);
        bytes.extend_from_slice(self.room.as_bytes());
        bytes.extend_from_slice(self.authority.as_bytes());
        bytes.extend_from_slice(self.member.as_bytes());
        bytes.extend_from_slice(&self.generation.to_be_bytes());
        bytes.extend_from_slice(&self.issued_at.to_be_bytes());
        bytes.push(u8::from(self.revoked));
        bytes.extend_from_slice(&(self.name.len() as u16).to_be_bytes());
        bytes.extend_from_slice(self.name.as_bytes());
        bytes
    }
    fn verify(&self, authority: PublicKey, room: &str) -> Result<()> {
        ensure!(
            self.version == 1
                && self.authority == authority
                && self.room == room
                && self.member != authority
                && self.generation > 0
                && self.issued_at > 0
                && self.issued_at <= timestamp().saturating_add(300)
                && normalized_display_name(&self.name).as_deref() == Some(self.name.as_str())
                && self.signature.len() == 86,
            "Некорректное решение о доступе к комнате"
        );
        let bytes = URL_SAFE_NO_PAD.decode(&self.signature)?;
        authority
            .verify(
                &self.signed_bytes(),
                &Signature::try_from(bytes.as_slice())?,
            )
            .context("Подпись решения о доступе не совпала")?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct StoredAccess {
    version: u8,
    decisions: Vec<AccessDecision>,
}

pub(super) struct AccessStore {
    authority: PublicKey,
    room: String,
    path: PathBuf,
    decisions: Mutex<BTreeMap<PublicKey, AccessDecision>>,
}
impl AccessStore {
    pub(super) fn load(settings: &Path, invitation: &Invite) -> Result<Self> {
        let room = invitation.room_id();
        let path = settings
            .join("RoomAdmission")
            .join(format!("{room}.access.json"));
        let mut decisions = BTreeMap::new();
        match std::fs::read(&path) {
            Ok(bytes) => {
                let stored: StoredAccess = serde_json::from_slice(&bytes)
                    .context("Повреждён сохранённый список доступа к комнате")?;
                ensure!(
                    stored.version == 1,
                    "Список доступа создан более новой версией Campfire"
                );
                for decision in stored.decisions {
                    decision.verify(invitation.host.id, &room)?;
                    ensure!(
                        decisions.insert(decision.member, decision).is_none(),
                        "Сохранённый список доступа содержит повтор ключа"
                    );
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).context("Не удалось прочитать список доступа к комнате");
            }
        }
        Ok(Self {
            authority: invitation.host.id,
            room,
            path,
            decisions: Mutex::new(decisions),
        })
    }
    pub(super) fn is_revoked(&self, member: PublicKey) -> bool {
        self.decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&member)
            .is_some_and(|decision| decision.revoked)
    }
    pub(super) fn decision(&self, member: PublicKey) -> Option<AccessDecision> {
        self.decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&member)
            .cloned()
    }
    pub(super) fn for_members(&self, members: &[PublicKey]) -> Vec<AccessDecision> {
        let decisions = self
            .decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        members
            .iter()
            .filter_map(|member| decisions.get(member).cloned())
            .collect()
    }
    pub(super) fn all(&self) -> Vec<AccessDecision> {
        self.decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .cloned()
            .collect()
    }
    pub(super) fn apply(&self, decision: AccessDecision) -> Result<bool> {
        Ok(!self.apply_many(vec![decision])?.is_empty())
    }
    pub(super) fn apply_many(&self, incoming: Vec<AccessDecision>) -> Result<Vec<AccessDecision>> {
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
                    ensure!(
                        current == &decision,
                        "Получены разные решения доступа с одним поколением"
                    );
                    continue;
                }
            }
            updated.insert(decision.member, decision.clone());
            changed.push(decision);
        }
        if !changed.is_empty() {
            self.save(&updated)?;
            *decisions = updated;
        }
        Ok(changed)
    }
    pub(super) fn set(
        &self,
        identity: &SecretKey,
        member: PublicKey,
        name: &str,
        revoked: bool,
    ) -> Result<AccessDecision> {
        ensure!(
            identity.public() == self.authority,
            "Доступ изменяет только создатель комнаты"
        );
        ensure!(
            member != self.authority,
            "Создатель не может отозвать собственный доступ"
        );
        let mut decisions = self
            .decisions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(current) = decisions.get(&member)
            && current.revoked == revoked
        {
            return Ok(current.clone());
        }
        let generation = decisions
            .get(&member)
            .map_or(0, |current| current.generation)
            .checked_add(1)
            .context("Исчерпаны поколения доступа к комнате")?;
        let mut decision = AccessDecision {
            version: 1,
            room: self.room.clone(),
            authority: self.authority,
            member,
            generation,
            revoked,
            issued_at: timestamp(),
            name: normalized_display_name(name)
                .unwrap_or_else(|| member.to_string().chars().take(12).collect()),
            signature: String::new(),
        };
        decision.signature =
            URL_SAFE_NO_PAD.encode(identity.sign(&decision.signed_bytes()).to_bytes());
        decision.verify(self.authority, &self.room)?;
        let mut updated = decisions.clone();
        updated.insert(member, decision.clone());
        self.save(&updated)?;
        *decisions = updated;
        Ok(decision)
    }
    fn save(&self, decisions: &BTreeMap<PublicKey, AccessDecision>) -> Result<()> {
        write_access_file(&self.path, decisions.values().cloned().collect())
            .context("Не удалось сохранить изменение доступа к комнате")
    }
}

pub(super) fn write_access_file(
    path: &std::path::Path,
    decisions: Vec<AccessDecision>,
) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&StoredAccess {
        version: 1,
        decisions,
    })?;
    std::fs::create_dir_all(path.parent().context("Не найдена папка политики доступа")?)?;
    // One authoritative file: no fallible backup write after committing the policy.
    crate::storage::write_atomically(path, &bytes)
}

pub(super) fn close_revoked(connection: &Connection, decision: &AccessDecision) -> Result<()> {
    connection.close(CLOSE_CODE.into(), &close_reason_bytes(decision)?);
    Ok(())
}
fn close_reason_bytes(decision: &AccessDecision) -> Result<Vec<u8>> {
    let mut reason = CLOSE_PREFIX.to_vec();
    reason.extend(serde_json::to_vec(decision)?);
    ensure!(
        reason.len() <= MAX_CLOSE_BYTES,
        "Подтверждение отзыва слишком большое"
    );
    Ok(reason)
}
pub(super) fn decision_from_close(connection: &Connection) -> Option<AccessDecision> {
    let ConnectionError::ApplicationClosed(close) = connection.close_reason()? else {
        return None;
    };
    if close.error_code != CLOSE_CODE.into() || close.reason.len() > MAX_CLOSE_BYTES {
        return None;
    }
    serde_json::from_slice(close.reason.strip_prefix(CLOSE_PREFIX)?).ok()
}

#[derive(Debug)]
pub(super) struct RevokedAccess;
impl std::fmt::Display for RevokedAccess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Доступ этого ключа к комнате отозван создателем")
    }
}
impl std::error::Error for RevokedAccess {}

mod profile_backup;
#[cfg(test)]
pub(crate) use profile_backup::export_profile_access;
pub(super) use profile_backup::merge_profile_access;
pub(crate) use profile_backup::validate_profile_access;

#[cfg(test)]
mod tests;

// Until one connection is authenticated, a cached denial may be older than a restoration
// held by another neighbor. Handshakes stay closed while the effective policy denies us.
pub(super) struct SelfAccessRecovery {
    deadline: Option<std::time::Instant>,
}
impl SelfAccessRecovery {
    pub(super) fn new(now: std::time::Instant) -> Self {
        Self {
            deadline: Some(now + std::time::Duration::from_secs(15)),
        }
    }
    pub(super) fn confirmed(&mut self) {
        self.deadline = None;
    }
    pub(super) fn waiting(&self, now: std::time::Instant) -> bool {
        self.deadline.is_some_and(|deadline| now < deadline)
    }
}
