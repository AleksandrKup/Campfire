use super::{Invite, timestamp};
use crate::chat::MessageKey;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedPin {
    version: u8,
    room: String,
    authority: PublicKey,
    pub key: MessageKey,
    generation: u64,
    pub pinned: bool,
    pub issued_at: u64,
    signature: String,
}
impl SharedPin {
    fn signed_bytes(&self) -> Vec<u8> {
        let mut bytes = b"campfire/shared-pin/1\0".to_vec();
        bytes.push(self.version);
        bytes.extend_from_slice(self.room.as_bytes());
        bytes.extend_from_slice(self.authority.as_bytes());
        bytes.extend_from_slice(self.key.author().as_bytes());
        bytes.extend_from_slice(&(self.key.id().len() as u16).to_be_bytes());
        bytes.extend_from_slice(self.key.id().as_bytes());
        bytes.extend_from_slice(&self.generation.to_be_bytes());
        bytes.push(u8::from(self.pinned));
        bytes.extend_from_slice(&self.issued_at.to_be_bytes());
        bytes
    }
    fn verify(&self, invitation: &Invite) -> Result<()> {
        let author: PublicKey = self
            .key
            .author()
            .parse()
            .context("Некорректный автор закрепления")?;
        ensure!(
            self.version == 1
                && self.room == invitation.room_id()
                && self.authority == invitation.host.id
                && self
                    .key
                    .is_valid(|candidate| author.to_string() == candidate)
                && self.generation > 0
                && self.issued_at > 0
                && self.issued_at <= timestamp().saturating_add(300)
                && self.signature.len() == 86,
            "Некорректное общее закрепление"
        );
        self.authority
            .verify(
                &self.signed_bytes(),
                &Signature::try_from(URL_SAFE_NO_PAD.decode(&self.signature)?.as_slice())?,
            )
            .context("Подпись общего закрепления не совпала")?;
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
struct StoredPins {
    version: u8,
    decisions: Vec<SharedPin>,
}
pub(super) struct SharedPins {
    invitation: Invite,
    path: PathBuf,
    decisions: BTreeMap<MessageKey, SharedPin>,
}
impl SharedPins {
    pub(super) fn load(settings: &Path, invitation: &Invite) -> Result<Self> {
        let path = settings
            .join("RoomPins")
            .join(format!("{}.json", invitation.room_id()));
        let mut decisions = BTreeMap::new();
        match std::fs::read(&path) {
            Ok(bytes) => {
                let stored: StoredPins =
                    serde_json::from_slice(&bytes).context("Повреждён список общих закреплений")?;
                ensure!(
                    stored.version == 1,
                    "Список закреплений создан более новой версией Campfire"
                );
                for decision in stored.decisions {
                    decision.verify(invitation)?;
                    ensure!(
                        decisions.insert(decision.key.clone(), decision).is_none(),
                        "Повтор общего закрепления"
                    );
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Не удалось прочитать общие закрепления"),
        }
        Ok(Self {
            invitation: invitation.clone(),
            path,
            decisions,
        })
    }
    pub(super) fn all(&self) -> Vec<SharedPin> {
        self.decisions.values().cloned().collect()
    }
    pub(super) fn apply(&mut self, decision: SharedPin) -> Result<bool> {
        Ok(!self.apply_many(vec![decision])?.is_empty())
    }
    pub(super) fn apply_many(&mut self, incoming: Vec<SharedPin>) -> Result<Vec<SharedPin>> {
        ensure!(
            incoming.len() <= 64,
            "Слишком большой пакет общих закреплений"
        );
        for decision in &incoming {
            decision.verify(&self.invitation)?;
        }
        let mut updated = self.decisions.clone();
        let mut changed = Vec::new();
        for decision in incoming {
            if let Some(current) = updated.get(&decision.key) {
                if decision.generation < current.generation {
                    continue;
                }
                if decision.generation == current.generation {
                    ensure!(
                        *current == decision,
                        "Конфликт поколений общего закрепления"
                    );
                    continue;
                }
            }
            updated.insert(decision.key.clone(), decision.clone());
            changed.push(decision);
        }
        if !changed.is_empty() {
            std::fs::create_dir_all(self.path.parent().unwrap())?;
            let bytes = serde_json::to_vec_pretty(&StoredPins {
                version: 1,
                decisions: updated.values().cloned().collect(),
            })?;
            crate::storage::write_atomically(&self.path, &bytes)?;
            self.decisions = updated;
        }
        Ok(changed)
    }
    pub(super) fn set(
        &mut self,
        identity: &SecretKey,
        key: MessageKey,
        pinned: bool,
    ) -> Result<SharedPin> {
        ensure!(
            identity.public() == self.invitation.host.id,
            "Общие закрепления изменяет создатель комнаты"
        );
        if let Some(current) = self.decisions.get(&key)
            && current.pinned == pinned
        {
            return Ok(current.clone());
        }
        let generation = self
            .decisions
            .get(&key)
            .map_or(0, |pin| pin.generation)
            .checked_add(1)
            .context("Исчерпаны поколения общего закрепления")?;
        let mut decision = SharedPin {
            version: 1,
            room: self.invitation.room_id(),
            authority: identity.public(),
            key,
            generation,
            pinned,
            issued_at: timestamp(),
            signature: String::new(),
        };
        decision.signature =
            URL_SAFE_NO_PAD.encode(identity.sign(&decision.signed_bytes()).to_bytes());
        self.apply(decision.clone())?;
        Ok(decision)
    }
}

pub(super) fn send(
    sender: tokio::sync::mpsc::Sender<super::RoomMessage>,
    decisions: Vec<SharedPin>,
) {
    tokio::spawn(async move {
        for batch in decisions.chunks(64) {
            if sender
                .send(super::RoomMessage::SharedPins(batch.to_vec()))
                .await
                .is_err()
            {
                break;
            }
        }
    });
}

#[cfg(feature = "test-support")]
pub(crate) mod tests;
