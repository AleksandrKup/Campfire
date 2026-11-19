use super::{InternalRoomEvent, Invite, Member, random_id, timestamp};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf, sync::Mutex, time::Duration};
use tokio::sync::{mpsc, oneshot};

pub(super) const REQUEST_LIFETIME: Duration = Duration::from_secs(120);
const PERMIT_LIFETIME: u64 = 7 * 24 * 60 * 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Permit {
    version: u8,
    room: String,
    member: PublicKey,
    issued: u64,
    expires: u64,
    signature: String,
}

impl Permit {
    fn signed_bytes(&self) -> Vec<u8> {
        let mut bytes = b"campfire/room-admission/2\0".to_vec();
        bytes.push(self.version);
        bytes.extend_from_slice(self.room.as_bytes());
        bytes.extend_from_slice(self.member.as_bytes());
        bytes.extend_from_slice(&self.issued.to_be_bytes());
        bytes.extend_from_slice(&self.expires.to_be_bytes());
        bytes
    }

    fn issue(invite: &Invite, host: &SecretKey, member: PublicKey) -> Self {
        let issued = timestamp();
        let mut permit = Self {
            version: 2,
            room: invite.room_id(),
            member,
            issued,
            expires: issued + PERMIT_LIFETIME,
            signature: String::new(),
        };
        permit.signature = URL_SAFE_NO_PAD.encode(host.sign(&permit.signed_bytes()).to_bytes());
        permit
    }

    pub(super) fn verify(&self, invite: &Invite, member: PublicKey) -> Result<()> {
        invite.validate()?;
        let now = timestamp();
        ensure!(
            self.version == 2 && self.room == invite.room_id() && self.member == member,
            "Допуск выдан другому ключу или другой комнате"
        );
        ensure!(
            self.issued <= now.saturating_add(300)
                && self.expires > now
                && self.expires > self.issued
                && self.expires - self.issued <= PERMIT_LIFETIME,
            "Срок допуска истёк или часы компьютера настроены неверно"
        );
        let signature = URL_SAFE_NO_PAD.decode(&self.signature)?;
        let signature = Signature::try_from(signature.as_slice())?;
        invite.host.id.verify(&self.signed_bytes(), &signature)?;
        Ok(())
    }
}

pub(super) struct Admission {
    invite: Invite,
    identity: SecretKey,
    directory: PathBuf,
    approved: Mutex<BTreeSet<PublicKey>>,
    own_permit: Mutex<Option<Permit>>,
}

impl Admission {
    pub(super) fn load(
        settings: &std::path::Path,
        invite: Invite,
        identity: SecretKey,
    ) -> Result<Self> {
        invite.validate()?;
        let directory = settings.join("RoomAdmission");
        std::fs::create_dir_all(&directory)?;
        let approved_path = directory.join(format!("{}.approved.json", invite.room_id()));
        let approved = if identity.public() == invite.host.id {
            match std::fs::read(&approved_path) {
                Ok(bytes) => serde_json::from_slice(&bytes)
                    .context("Не удалось прочитать сохранённые допуски комнаты")?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
                Err(error) => return Err(error.into()),
            }
        } else {
            BTreeSet::new()
        };
        let permit_path = directory.join(format!("{}.permit.json", invite.room_id()));
        let own_permit = std::fs::read(permit_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Permit>(&bytes).ok())
            .filter(|permit| permit.verify(&invite, identity.public()).is_ok());
        Ok(Self {
            invite,
            identity,
            directory,
            approved: Mutex::new(approved),
            own_permit: Mutex::new(own_permit),
        })
    }

    pub(super) fn own_permit(&self) -> Option<Permit> {
        self.own_permit.lock().unwrap().clone()
    }

    pub(super) fn remember_permit(&self, permit: Permit) -> Result<()> {
        permit.verify(&self.invite, self.identity.public())?;
        crate::storage::save_json(
            &self
                .directory
                .join(format!("{}.permit.json", self.invite.room_id())),
            &permit,
        )?;
        *self.own_permit.lock().unwrap() = Some(permit);
        Ok(())
    }

    pub(super) async fn authorize(
        &self,
        member: &Member,
        permit: Option<&Permit>,
        internal: &mpsc::Sender<InternalRoomEvent>,
    ) -> Result<Option<Permit>> {
        if member.address.id == self.invite.host.id {
            return Ok(None);
        }
        if self.identity.public() != self.invite.host.id {
            permit
                .context("Создатель ещё не подтвердил вход этого ключа")?
                .verify(&self.invite, member.address.id)?;
            return Ok(None);
        }
        let known = self.approved.lock().unwrap().contains(&member.address.id);
        if !known {
            let id = random_id();
            let (decision, response) = oneshot::channel();
            internal
                .send(InternalRoomEvent::AdmissionRequested {
                    id: id.clone(),
                    member: member.clone(),
                    decision,
                })
                .await?;
            let allowed = tokio::time::timeout(REQUEST_LIFETIME, response).await;
            let _ = internal
                .send(InternalRoomEvent::AdmissionFinished(id))
                .await;
            ensure!(
                matches!(allowed, Ok(Ok(true))),
                "Вход не подтверждён создателем комнаты"
            );
            let mut approved = self.approved.lock().unwrap();
            let mut updated = approved.clone();
            updated.insert(member.address.id);
            crate::storage::save_json(
                &self
                    .directory
                    .join(format!("{}.approved.json", self.invite.room_id())),
                &updated,
            )?;
            *approved = updated;
        }
        Ok(Some(Permit::issue(
            &self.invite,
            &self.identity,
            member.address.id,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permits_bind_host_room_member_version_signature_and_expiration() {
        let host = SecretKey::generate();
        let member = SecretKey::generate().public();
        let invite = Invite {
            version: 2,
            host: host.public().into(),
            secret: "a".repeat(43),
            name: "Test".into(),
        };
        let permit = Permit::issue(&invite, &host, member);
        permit.verify(&invite, member).unwrap();
        assert!(
            Invite::parse(
                &invite
                    .encode()
                    .unwrap()
                    .replacen("campfire2:", "campfire1:", 1)
            )
            .is_err()
        );
        let mut obsolete = invite.clone();
        obsolete.version = 1;
        assert!(obsolete.encode().is_err());
        assert!(permit.verify(&obsolete, member).is_err());
        assert!(
            permit
                .verify(&invite, SecretKey::generate().public())
                .is_err()
        );
        let mut other_room = invite.clone();
        other_room.secret = "b".repeat(43);
        assert!(permit.verify(&other_room, member).is_err());
        let mut other_host = invite.clone();
        other_host.host = SecretKey::generate().public().into();
        assert_ne!(invite.room_id(), other_host.room_id());
        assert!(permit.verify(&other_host, member).is_err());
        let mut changed = permit.clone();
        changed.version = 1;
        assert!(changed.verify(&invite, member).is_err());
        changed = permit.clone();
        changed.expires = timestamp() - 1;
        assert!(changed.verify(&invite, member).is_err());
        changed = permit;
        changed.signature = URL_SAFE_NO_PAD.encode([0; 64]);
        assert!(changed.verify(&invite, member).is_err());
    }
}
