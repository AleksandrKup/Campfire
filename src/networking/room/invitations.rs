use super::{Invite, timestamp};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{EndpointAddr, SecretKey, Signature};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InvitationLifetime {
    OneHour,
    OneDay,
    #[default]
    SevenDays,
}

impl InvitationLifetime {
    pub const ALL: [Self; 3] = [Self::OneHour, Self::OneDay, Self::SevenDays];
    pub fn label(self) -> &'static str {
        match self {
            Self::OneHour => "1 час",
            Self::OneDay => "1 день",
            Self::SevenDays => "7 дней",
        }
    }
    fn seconds(self) -> u64 {
        match self {
            Self::OneHour => 3600,
            Self::OneDay => 24 * 3600,
            Self::SevenDays => 7 * 24 * 3600,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InvitationValidity {
    pub issued_at: u64,
    pub expires_at: u64,
    signature: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) automatic_admission: bool,
}

#[derive(Debug)]
pub(super) struct ExpiredInvitation;
impl std::fmt::Display for ExpiredInvitation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Срок приглашения истёк. Попросите создателя выдать новое приглашение")
    }
}
impl std::error::Error for ExpiredInvitation {}

impl Invite {
    pub(crate) fn include_participants<'a>(
        &mut self,
        participants: impl IntoIterator<Item = &'a EndpointAddr>,
    ) {
        if !self.validity.automatic_admission {
            return;
        }
        use iroh::TransportAddr;
        let mut included = std::collections::BTreeSet::from([self.host.id]);
        self.participant_routes = participants
            .into_iter()
            .cloned()
            .chain(std::mem::take(&mut self.participant_routes))
            .filter(|address| included.insert(address.id))
            .take(8)
            .map(|address| {
                EndpointAddr::from_parts(
                    address.id,
                    address
                        .addrs
                        .iter()
                        .filter(|route| matches!(route, TransportAddr::Relay(_)))
                        .chain(
                            address
                                .addrs
                                .iter()
                                .filter(|route| matches!(route, TransportAddr::Ip(_))),
                        )
                        .take(4)
                        .cloned(),
                )
            })
            .collect();
    }

    pub fn create(host: EndpointAddr, secret: String, identity: &SecretKey) -> Result<Self> {
        let mut invite = Self {
            version: 2,
            admission_seed: None,
            participant_routes: Vec::new(),
            host,
            secret,
            private_call_members: None,
            name: super::default_room_name(),
            validity: InvitationValidity {
                issued_at: 0,
                expires_at: 0,
                signature: String::new(),
                automatic_admission: false,
            },
        };
        invite.renew(identity, InvitationLifetime::default())?;
        Ok(invite)
    }

    fn invitation_bytes(&self) -> Vec<u8> {
        let mut bytes = if self.validity.automatic_admission {
            b"campfire/invitation/automatic/1\0".to_vec()
        } else {
            b"campfire/invitation/2\0".to_vec()
        };
        bytes.extend_from_slice(self.room_id().as_bytes());
        bytes.extend_from_slice(&self.validity.issued_at.to_be_bytes());
        bytes.extend_from_slice(&self.validity.expires_at.to_be_bytes());
        bytes
    }

    pub(super) fn renew(
        &mut self,
        identity: &SecretKey,
        lifetime: InvitationLifetime,
    ) -> Result<()> {
        self.renew_at(identity, lifetime, timestamp())
    }

    pub(super) fn enable_automatic_admission(
        &mut self,
        identity: &SecretKey,
        lifetime: InvitationLifetime,
    ) -> Result<()> {
        if self.private_call_members.is_none() {
            self.validity.automatic_admission = true;
        }
        self.renew(identity, lifetime)
    }

    pub(super) fn renew_at(
        &mut self,
        identity: &SecretKey,
        lifetime: InvitationLifetime,
        issued_at: u64,
    ) -> Result<()> {
        ensure!(
            identity.public() == self.host.id,
            "Новое приглашение может выдать только создатель комнаты"
        );
        self.validity.issued_at = issued_at;
        self.validity.expires_at = issued_at
            .checked_add(lifetime.seconds())
            .ok_or_else(|| anyhow::anyhow!("Неверное время приглашения"))?;
        self.validity.signature =
            URL_SAFE_NO_PAD.encode(identity.sign(&self.invitation_bytes()).to_bytes());
        self.validate()
    }

    pub(super) fn validate_signature(&self) -> Result<()> {
        ensure!(
            self.validity.expires_at > self.validity.issued_at
                && self.validity.expires_at - self.validity.issued_at
                    <= InvitationLifetime::SevenDays.seconds()
                && self.validity.signature.len() == 86,
            "Неверный срок приглашения"
        );
        let bytes = URL_SAFE_NO_PAD
            .decode(&self.validity.signature)
            .map_err(|_| {
                anyhow::anyhow!("Подпись приглашения повреждена. Попросите новое приглашение")
            })?;
        let signature = Signature::try_from(bytes.as_slice())?;
        self.host
            .id
            .verify(&self.invitation_bytes(), &signature)
            .map_err(|_| {
                anyhow::anyhow!("Подпись приглашения не совпала. Попросите новое приглашение")
            })?;
        Ok(())
    }

    pub fn is_expired(&self) -> bool {
        self.validity.expires_at <= timestamp()
    }

    pub(super) fn ensure_unexpired_at(&self, now: u64) -> Result<()> {
        self.validate()?;
        ensure!(
            self.validity.issued_at <= now.saturating_add(300),
            "Проверьте часы компьютера: приглашение выдано в будущем"
        );
        if self.validity.expires_at <= now {
            return Err(ExpiredInvitation.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitation_deadline_is_signed_and_renewal_keeps_the_room_identity() {
        let host = SecretKey::generate();
        let mut invite = Invite::create(host.public().into(), "a".repeat(43), &host).unwrap();
        let room_id = invite.room_id();
        let mut missing_deadline = serde_json::to_value(&invite).unwrap();
        missing_deadline.as_object_mut().unwrap().remove("validity");
        let obsolete = format!(
            "campfire:{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&missing_deadline).unwrap())
        );
        assert!(
            Invite::parse(&obsolete)
                .err()
                .expect("An invitation without a deadline must be rejected")
                .to_string()
                .contains("устарело")
        );
        let issued = 1_800_000_000;
        invite
            .renew_at(&host, InvitationLifetime::OneHour, issued)
            .unwrap();
        invite.ensure_unexpired_at(issued + 3599).unwrap();
        assert!(
            invite
                .ensure_unexpired_at(issued + 3600)
                .unwrap_err()
                .is::<ExpiredInvitation>()
        );
        let mut edited = invite.clone();
        edited.validity.expires_at += 1;
        assert!(edited.validate().is_err());
        edited = invite.clone();
        edited.host = SecretKey::generate().public().into();
        assert!(edited.validate().is_err());
        edited = invite.clone();
        edited.secret = "b".repeat(43);
        assert!(edited.validate().is_err());
        assert!(
            invite
                .renew(&SecretKey::generate(), InvitationLifetime::OneDay)
                .is_err()
        );
        for lifetime in InvitationLifetime::ALL {
            invite.renew_at(&host, lifetime, issued + 7200).unwrap();
            assert_eq!(invite.room_id(), room_id);
            assert_eq!(
                invite.validity.expires_at - invite.validity.issued_at,
                lifetime.seconds()
            );
            let restored = Invite::parse(&invite.encode().unwrap()).unwrap();
            assert_eq!(restored.validity.expires_at, invite.validity.expires_at);
        }
    }
}
