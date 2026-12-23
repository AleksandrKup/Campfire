use super::protocol::decode_signature;
use super::{InternalRoomEvent, Invite, Member, random_id, timestamp};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use campfire_application::room::admission::AdmissionFailure;
use iroh::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

pub(super) mod handoff;

pub(super) const REQUEST_LIFETIME: Duration = Duration::from_secs(120);
// Preserve the signed time window for existing clients and delegated leases.
// In a shared room the creator's signature also proves a prior admission.
const PERMIT_LIFETIME: u64 = 7 * 24 * 60 * 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Permit {
    version: u8,
    room: String,
    member: PublicKey,
    issued: u64,
    expires: u64,
    signature: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) delegation: Option<Box<super::delegations::AdmissionDelegation>>,
}

impl Permit {
    fn signed_bytes(&self) -> Vec<u8> {
        let mut bytes = if self.version == 3 {
            b"campfire/room-admission/3\0".to_vec()
        } else {
            b"campfire/room-admission/2\0".to_vec()
        };
        bytes.push(self.version);
        bytes.extend_from_slice(self.room.as_bytes());
        bytes.extend_from_slice(self.member.as_bytes());
        bytes.extend_from_slice(&self.issued.to_be_bytes());
        bytes.extend_from_slice(&self.expires.to_be_bytes());
        if let Some(certificate) = &self.delegation {
            bytes.extend_from_slice(certificate.member.as_bytes());
            bytes.extend_from_slice(&certificate.digest());
        }
        bytes
    }

    fn issue(invite: &Invite, host: &SecretKey, member: PublicKey) -> Self {
        Self::issue_at(invite, host, member, timestamp())
    }

    pub(super) fn issue_at(
        invite: &Invite,
        host: &SecretKey,
        member: PublicKey,
        issued: u64,
    ) -> Self {
        let mut permit = Self {
            version: 2,
            room: invite.room_id(),
            member,
            issued,
            expires: issued + PERMIT_LIFETIME,
            signature: String::new(),
            delegation: None,
        };
        permit.signature = URL_SAFE_NO_PAD.encode(host.sign(&permit.signed_bytes()).to_bytes());
        permit
    }

    fn issue_delegated(
        invite: &Invite,
        identity: &SecretKey,
        member: PublicKey,
        certificate: super::delegations::AdmissionDelegation,
    ) -> Result<Self> {
        certificate.verify(invite.host.id, &invite.room_id())?;
        ensure!(
            invite.private_call_members.is_none()
                && certificate.member == identity.public()
                && certificate.active_at(timestamp()),
            AdmissionFailure::AuthorityUnavailable
        );
        let issued = timestamp();
        let mut permit = Self {
            version: 3,
            room: invite.room_id(),
            member,
            issued,
            expires: issued
                .saturating_add(PERMIT_LIFETIME)
                .min(certificate.expires_at),
            signature: String::new(),
            delegation: Some(Box::new(certificate)),
        };
        permit.signature = URL_SAFE_NO_PAD.encode(identity.sign(&permit.signed_bytes()).to_bytes());
        permit.verify(invite, member)?;
        Ok(permit)
    }
    pub(super) fn delegated_by(&self) -> Option<PublicKey> {
        self.delegation
            .as_ref()
            .map(|certificate| certificate.member)
    }
    fn is_creator_membership(&self, invite: &Invite) -> bool {
        !invite.is_private_call()
            && self.version == 2
            && self.delegation.is_none()
            && self.issued.checked_add(PERMIT_LIFETIME) == Some(self.expires)
    }

    pub(super) fn verify(&self, invite: &Invite, member: PublicKey) -> Result<()> {
        invite.validate()?;
        invite.ensure_private_call_member(member)?;
        let now = timestamp();
        ensure!(
            self.room == invite.room_id() && self.member == member,
            AdmissionFailure::PermitInvalid
        );
        ensure!(
            self.issued > 0
                && (self.expires > now || self.is_creator_membership(invite))
                && self.expires > self.issued
                && self.expires - self.issued <= PERMIT_LIFETIME,
            AdmissionFailure::PermitExpired
        );
        let signature =
            decode_signature(&self.signature).context(AdmissionFailure::PermitInvalid)?;
        let issuer = match (self.version, &self.delegation) {
            (2, None) => invite.host.id,
            (3, Some(certificate)) => {
                certificate.verify(invite.host.id, &invite.room_id())?;
                ensure!(
                    invite.private_call_members.is_none()
                        && certificate.active_at(now)
                        && self.expires <= certificate.expires_at
                        && self.issued >= certificate.issued_at.saturating_sub(300),
                    AdmissionFailure::PermitInvalid
                );
                certificate.member
            }
            _ => anyhow::bail!(AdmissionFailure::ProtocolMismatch),
        };
        issuer
            .verify(&self.signed_bytes(), &signature)
            .context(AdmissionFailure::PermitInvalid)?;
        // Distinguish skew only for an authentic, correctly scoped permit.
        // A forged timestamp must never qualify for the renewal fallback.
        ensure!(
            self.issued <= now.saturating_add(300),
            AdmissionFailure::PermitFromFuture
        );
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "authority", rename_all = "snake_case")]
enum ApprovalAuthority {
    Creator,
    Organizer {
        issuer: PublicKey,
        permission_epoch: u64,
    },
}

#[derive(Clone, Serialize, Deserialize)]
struct RoomApprovals {
    version: u8,
    members: BTreeMap<PublicKey, ApprovalAuthority>,
    // A witness can recognize a previous automatic admission locally. It
    // has no authority to issue a certificate to this or any other key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    witnessed: Option<WitnessedMembers>,
}

#[derive(Clone, Serialize, Deserialize)]
struct WitnessedMembers {
    room: String,
    observer: PublicKey,
    members: BTreeSet<PublicKey>,
}

impl RoomApprovals {
    fn read(directory: &std::path::Path, invite: &Invite, owner: PublicKey) -> Result<Self> {
        let approved_path = directory.join(format!("{}.approved.json", invite.room_id()));
        let approved = if let Some(members) = &invite.private_call_members {
            RoomApprovals::new(
                members
                    .iter()
                    .map(|member| (*member, ApprovalAuthority::Creator))
                    .collect(),
            )
        } else {
            match std::fs::read(&approved_path) {
                Ok(bytes) => match serde_json::from_slice::<StoredApprovals>(&bytes)
                    .context(AdmissionFailure::LocalPolicyInvalid)?
                {
                    StoredApprovals::Scoped(mut approvals) => {
                        check_policy_version(approvals.version, 1)?;
                        if approvals.witnessed.as_ref().is_some_and(|peers| {
                            peers.observer != owner || peers.room != invite.room_id()
                        }) {
                            approvals.witnessed = None;
                        }
                        approvals
                    }
                    // Legacy approvals were creator-only before delegated admission.
                    // An organizer cannot infer an epoch from a bare saved key.
                    StoredApprovals::Legacy(members) if owner == invite.host.id => {
                        RoomApprovals::new(
                            members
                                .into_iter()
                                .map(|member| (member, ApprovalAuthority::Creator))
                                .collect(),
                        )
                    }
                    StoredApprovals::Legacy(_) => RoomApprovals::new(BTreeMap::new()),
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    RoomApprovals::new(BTreeMap::new())
                }
                Err(error) => return Err(error).context(AdmissionFailure::LocalPolicyUnreadable),
            }
        };
        Ok(approved)
    }

    fn new(members: BTreeMap<PublicKey, ApprovalAuthority>) -> Self {
        Self {
            version: 1,
            members,
            witnessed: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredApprovals {
    Scoped(RoomApprovals),
    Legacy(BTreeSet<PublicKey>),
}

pub(super) fn check_policy_version(stored: u8, supported: u8) -> Result<(), AdmissionFailure> {
    match stored.cmp(&supported) {
        std::cmp::Ordering::Greater => Err(AdmissionFailure::LocalPolicyNewerVersion),
        std::cmp::Ordering::Less => Err(AdmissionFailure::LocalPolicyInvalid),
        std::cmp::Ordering::Equal => Ok(()),
    }
}

pub(super) struct Admission {
    pub(super) access: super::access::AccessStore,
    pub(super) delegations: super::delegations::Delegations,
    invite: Invite,
    current_invitation: Mutex<Invite>,
    identity: SecretKey,
    directory: PathBuf,
    approved: Mutex<RoomApprovals>,
    own_permit: Mutex<Option<Permit>>,
    #[cfg(feature = "test-support")]
    pub(super) retry_once:
        Mutex<BTreeMap<PublicKey, (AdmissionFailure, std::sync::mpsc::Sender<()>)>>,
}

impl Admission {
    pub(super) fn load(
        settings: &std::path::Path,
        invite: Invite,
        identity: SecretKey,
    ) -> Result<Self> {
        invite.validate()?;
        let access = super::access::AccessStore::load(settings, &invite)?;
        let delegations = super::delegations::Delegations::load(settings, &invite)?;
        let directory = settings.join("RoomAdmission");
        std::fs::create_dir_all(&directory).context(AdmissionFailure::LocalPolicyUnreadable)?;
        let approved = RoomApprovals::read(&directory, &invite, identity.public())?;
        let permit_path = directory.join(format!("{}.permit.json", invite.room_id()));
        let own_permit = std::fs::read(permit_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Permit>(&bytes).ok())
            .filter(|permit| permit.verify(&invite, identity.public()).is_ok());
        let admission = Self {
            access,
            delegations,
            current_invitation: Mutex::new(invite.clone()),
            invite,
            identity,
            directory,
            approved: Mutex::new(approved),
            own_permit: Mutex::new(own_permit),
            #[cfg(feature = "test-support")]
            retry_once: Mutex::default(),
        };
        if let Some(certificate) = admission.own_permit().and_then(|permit| permit.delegation) {
            admission.delegations.apply_many(vec![*certificate])?;
        }
        admission.refresh_own_permit()?;
        Ok(admission)
    }

    pub(super) fn ensure_access(&self, member: PublicKey) -> Result<()> {
        if self.access.is_revoked(member) {
            return Err(AdmissionFailure::AccessRevoked.into());
        }
        Ok(())
    }
    pub(super) fn set_access(
        &self,
        member: PublicKey,
        name: &str,
        revoked: bool,
    ) -> Result<super::AccessDecision> {
        self.access.set(&self.identity, member, name, revoked)
    }

    pub(super) fn can_approve(&self) -> bool {
        self.identity.public() == self.invite.host.id
            || (self.invite.private_call_members.is_none()
                && !self.access.is_revoked(self.identity.public())
                && self.delegations.active(self.identity.public()).is_some())
    }
    pub(super) fn verify_permit(&self, permit: &Permit, member: PublicKey) -> Result<()> {
        self.ensure_access(member)?;
        permit.verify(&self.invite, member)?;
        if let Some(certificate) = &permit.delegation {
            ensure!(
                !self.access.is_revoked(certificate.member),
                AdmissionFailure::AuthorityRevoked
            );
            // A creator-signed organizer lease also admits that organizer personally.
            // Removing admission power does not revoke their individual room access.
            if member != certificate.member {
                self.delegations.ensure_current(certificate)?;
            }
        }
        Ok(())
    }
    pub(super) fn ensure_active_authority(&self, permit: &Permit, member: PublicKey) -> Result<()> {
        self.ensure_access(member)?;
        if let Some(certificate) = &permit.delegation
            && member != certificate.member
        {
            ensure!(
                !self.access.is_revoked(certificate.member),
                AdmissionFailure::AuthorityRevoked
            );
            // Existing voice sessions survive natural expiry, as with creator-issued permits.
            // Explicit revocation still closes their delegated authorizations immediately.
            self.delegations.ensure_not_revoked(certificate)?;
        }
        Ok(())
    }
    pub(super) fn refresh_own_permit(&self) -> Result<()> {
        if self.identity.public() == self.invite.host.id
            || self.invite.private_call_members.is_some()
            || self.access.is_revoked(self.identity.public())
        {
            return Ok(());
        }
        if self
            .own_permit()
            .is_some_and(|permit| self.verify_permit(&permit, self.identity.public()).is_ok())
        {
            return Ok(());
        }
        if let Some(certificate) = self.delegations.active(self.identity.public()) {
            let permit = Permit::issue_delegated(
                &self.invite,
                &self.identity,
                self.identity.public(),
                certificate,
            )?;
            self.remember_permit(permit)?;
        }
        Ok(())
    }
    pub(super) fn set_delegation(
        &self,
        member: PublicKey,
        name: &str,
        may_admit: bool,
    ) -> Result<super::delegations::AdmissionDelegation> {
        if may_admit {
            self.ensure_access(member)?;
        }
        self.delegations
            .set(&self.identity, member, name, may_admit)
    }
    pub(super) fn own_permit(&self) -> Option<Permit> {
        self.own_permit.lock().unwrap().clone()
    }

    // The transport has already authenticated this public key. An owner
    // dialing a previously approved participant can return its signed proof
    // in the first hello. The responding side cannot receive a second hello.
    pub(super) fn grant_for_returning_peer(&self, peer: PublicKey) -> Option<Permit> {
        (self.identity.public() == self.invite.host.id
            && !self.invite.is_private_call()
            && self.has_approved(&peer)
            && !self.access.is_revoked(peer))
        .then(|| Permit::issue(&self.invite, &self.identity, peer))
    }

    pub(super) fn returning_routes(&self) -> super::discovery::ReturningRoutes {
        if self.invite.is_private_call() {
            return Default::default();
        }
        let approvals = self.approved.lock().unwrap();
        let mut keys = BTreeSet::from([self.invite.host.id]);
        if self.identity.public() == self.invite.host.id {
            keys.extend(approvals.members.iter().filter_map(|(member, authority)| {
                (*authority == ApprovalAuthority::Creator).then_some(*member)
            }));
        } else if let Some(witnessed) = &approvals.witnessed {
            keys.extend(&witnessed.members);
        }
        keys.retain(|member| !self.access.is_revoked(*member));
        super::discovery::ReturningRoutes {
            members: keys,
            admitted_by_creator: self.own_permit().is_some_and(|permit| {
                permit.is_creator_membership(&self.invite)
                    && self.verify_permit(&permit, self.identity.public()).is_ok()
            }),
        }
    }

    pub(super) fn has_approved(&self, member: &PublicKey) -> bool {
        self.approval_authority().is_some_and(|authority| {
            self.approved.lock().unwrap().members.get(member) == Some(&authority)
        })
    }

    pub(super) fn witnessed_member(&self, member: &PublicKey) -> bool {
        !self.invite.is_private_call()
            && self.identity.public() != self.invite.host.id
            && self
                .approved
                .lock()
                .unwrap()
                .witnessed
                .as_ref()
                .is_some_and(|peers| peers.members.contains(member))
    }

    fn save_approvals(&self, updated: &RoomApprovals) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(updated)?;
        crate::storage::write_atomically(
            &self
                .directory
                .join(format!("{}.approved.json", self.invite.room_id())),
            &bytes,
        )
    }

    pub(super) fn remember_witnessed_member(&self, member: PublicKey) -> Result<()> {
        self.ensure_access(member)?;
        let mut approved = self.approved.lock().unwrap();
        if approved
            .witnessed
            .as_ref()
            .is_some_and(|peers| peers.members.contains(&member))
        {
            return Ok(());
        }
        let mut updated = approved.clone();
        updated
            .witnessed
            .get_or_insert_with(|| WitnessedMembers {
                room: self.invite.room_id(),
                observer: self.identity.public(),
                members: BTreeSet::new(),
            })
            .members
            .insert(member);
        self.save_approvals(&updated)?;
        *approved = updated;
        Ok(())
    }

    fn approval_authority(&self) -> Option<ApprovalAuthority> {
        if self.identity.public() == self.invite.host.id {
            Some(ApprovalAuthority::Creator)
        } else if !self.access.is_revoked(self.identity.public()) {
            self.delegations
                .active(self.identity.public())
                .map(|certificate| ApprovalAuthority::Organizer {
                    issuer: self.identity.public(),
                    permission_epoch: certificate.permission_epoch,
                })
        } else {
            None
        }
    }

    pub(super) fn invitation(&self) -> Invite {
        self.current_invitation.lock().unwrap().clone()
    }

    pub(super) fn remember_signed_validity(&self, invitation: &Invite) -> Result<bool> {
        invitation.ensure_unexpired_at(timestamp())?;
        ensure!(
            invitation.room_id() == self.invite.room_id(),
            AdmissionFailure::InvitationWrongRoom
        );
        let mut current = self.current_invitation.lock().unwrap();
        if invitation.validity.issued_at < current.validity.issued_at
            || (invitation.validity.issued_at == current.validity.issued_at
                && current.validity.automatic_admission
                && invitation.validity.expires_at <= current.validity.expires_at)
        {
            return Ok(false);
        }
        current.validity.clone_from(&invitation.validity);
        Ok(true)
    }

    pub(super) fn remember_invitation(&self, invitation: Invite) -> Result<bool> {
        invitation.validate()?;
        ensure!(
            invitation.room_id() == self.invite.room_id(),
            AdmissionFailure::InvitationWrongRoom
        );
        let mut current = self.current_invitation.lock().unwrap();
        ensure!(
            invitation.validity.issued_at >= current.validity.issued_at,
            AdmissionFailure::InvitationSuperseded
        );
        let changed = current.validity != invitation.validity
            || current.host != invitation.host
            || current.admission_seed != invitation.admission_seed
            || current.participant_routes != invitation.participant_routes;
        *current = invitation;
        Ok(changed)
    }

    pub(super) fn create_invitation(
        &self,
        lifetime: super::InvitationLifetime,
        address: iroh::EndpointAddr,
    ) -> Result<Invite> {
        ensure!(
            self.identity.public() == self.invite.host.id,
            AdmissionFailure::InvitationCreatorOnly
        );
        let mut invitation = self.invitation();
        invitation.host = address;
        let lifetime = if invitation.private_call_members.is_some() {
            super::InvitationLifetime::OneHour
        } else {
            lifetime
        };
        invitation.enable_automatic_admission(&self.identity, lifetime)?;
        Ok(invitation)
    }

    pub(super) fn remember_permit(&self, permit: Permit) -> Result<bool> {
        let own = self.identity.public();
        let verification = self.verify_permit(&permit, own);
        let mut current = self.own_permit.lock().unwrap();
        let membership = current.as_ref().filter(|existing| {
            existing.is_creator_membership(&self.invite)
                && self.verify_permit(existing, own).is_ok()
        });
        if let Err(error) = verification {
            // Older creators also send a new grant on every reconnect. If their
            // clock is ahead, keep using our independently verified receipt.
            if error.downcast_ref::<AdmissionFailure>() == Some(&AdmissionFailure::PermitFromFuture)
                && permit.is_creator_membership(&self.invite)
                && membership.is_some()
            {
                return Ok(false);
            }
            return Err(error);
        }
        if membership.is_some_and(|existing| {
            !permit.is_creator_membership(&self.invite) || existing.issued >= permit.issued
        }) {
            return Ok(false);
        }
        if self.invite.private_call_members.is_none() {
            crate::storage::save_json(
                &self
                    .directory
                    .join(format!("{}.permit.json", self.invite.room_id())),
                &permit,
            )?;
        }
        *current = Some(permit);
        Ok(true)
    }

    pub(super) async fn authorize(
        &self,
        member: &Member,
        permit: Option<&Permit>,
        invitation: &Invite,
        internal: &mpsc::Sender<InternalRoomEvent>,
    ) -> Result<Option<Permit>> {
        self.authorize_with_clock(member, permit, invitation, internal, timestamp)
            .await
    }

    async fn authorize_with_clock(
        &self,
        member: &Member,
        permit: Option<&Permit>,
        invitation: &Invite,
        internal: &mpsc::Sender<InternalRoomEvent>,
        clock: impl Fn() -> u64 + Send + Sync,
    ) -> Result<Option<Permit>> {
        invitation.validate()?;
        ensure!(
            invitation.room_id() == self.invite.room_id(),
            AdmissionFailure::InvitationWrongRoom
        );
        self.ensure_access(member.address.id)?;
        self.invite.ensure_private_call_member(member.address.id)?;
        #[cfg(feature = "test-support")]
        if let Some((failure, observed)) =
            self.retry_once.lock().unwrap().remove(&member.address.id)
        {
            let _ = observed.send(());
            return Err(failure.into());
        }
        if self.invite.private_call_members.is_some() {
            invitation.ensure_unexpired_at(clock())?;
        }
        if member.address.id == self.invite.host.id {
            return Ok(None);
        }
        // A creator-signed active organizer certificate explicitly admits its key.
        // This also lets an offline organizer learn a renewed certificate from a peer.
        if self.delegations.active(member.address.id).is_some() {
            return Ok(None);
        }
        if self.witnessed_member(&member.address.id) {
            return Ok(None);
        }
        if !self.can_approve() {
            if invitation.validity.automatic_admission
                && self.invite.private_call_members.is_none()
                && !permit
                    .is_some_and(|permit| self.verify_permit(permit, member.address.id).is_ok())
            {
                invitation.ensure_unexpired_at(clock())?;
                return Ok(None);
            }
            self.verify_permit(
                permit.context(AdmissionFailure::AwaitingApproval)?,
                member.address.id,
            )?;
            return Ok(None);
        }
        let authority = self
            .approval_authority()
            .context(AdmissionFailure::AuthorityUnavailable)?;
        let locally_approved = self
            .approved
            .lock()
            .unwrap()
            .members
            .get(&member.address.id)
            == Some(&authority);
        let verified =
            permit.filter(|permit| self.verify_permit(permit, member.address.id).is_ok());
        // A guest may still have the creator's signature after the creator
        // restored their key from a profile backup without local approvals.
        let restore_approval = authority == ApprovalAuthority::Creator
            && verified.is_some_and(|permit| permit.is_creator_membership(&self.invite));
        if !locally_approved && verified.is_some() && !restore_approval {
            // Preserve the original issuer. A connection must not silently turn a
            // delegated permit into an independent approval by another organizer.
            return Ok(None);
        }
        if !locally_approved && !restore_approval {
            invitation.ensure_unexpired_at(clock())?;
            if !invitation.validity.automatic_admission {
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
                // A timeout or a dropped decision leaves admission open for a retry.
                match allowed {
                    Ok(Ok(true)) => {}
                    Ok(Ok(false)) => return Err(AdmissionFailure::Rejected.into()),
                    _ => return Err(AdmissionFailure::AwaitingApproval.into()),
                }
                invitation.ensure_unexpired_at(clock())?;
            }
        }
        if !locally_approved {
            ensure!(
                self.approval_authority().as_ref() == Some(&authority),
                AdmissionFailure::AuthorityChanged
            );
            self.ensure_access(member.address.id)?;
            let mut approved = self.approved.lock().unwrap();
            let mut updated = approved.clone();
            updated.members.insert(member.address.id, authority.clone());
            self.save_approvals(&updated)?;
            *approved = updated;
        }
        self.ensure_access(member.address.id)?;
        ensure!(
            self.approval_authority().as_ref() == Some(&authority),
            AdmissionFailure::AuthorityChanged
        );
        // The guest already presented a valid, durable creator signature.
        // Reissuing it with today's timestamp can disconnect a slow clock.
        if restore_approval {
            return Ok(None);
        }
        let permit = if self.identity.public() == self.invite.host.id {
            Permit::issue(&self.invite, &self.identity, member.address.id)
        } else {
            let certificate = self
                .delegations
                .active(self.identity.public())
                .context(AdmissionFailure::AuthorityUnavailable)?;
            ensure!(
                authority
                    == ApprovalAuthority::Organizer {
                        issuer: self.identity.public(),
                        permission_epoch: certificate.permission_epoch
                    },
                AdmissionFailure::AuthorityChanged
            );
            Permit::issue_delegated(&self.invite, &self.identity, member.address.id, certificate)?
        };
        Ok(Some(permit))
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub(crate) async fn an_invitation_expiring_while_approval_is_pending_does_not_save_access() {
        use std::sync::{
            Arc,
            atomic::{AtomicU64, Ordering},
        };
        let host = SecretKey::generate();
        let mut invite = Invite::create(host.public().into(), "a".repeat(43), &host).unwrap();
        let issued = timestamp();
        invite
            .renew_at(&host, super::super::InvitationLifetime::OneHour, issued)
            .unwrap();
        let expires = invite.validity.expires_at;
        let directory = crate::storage::test_fixture_root()
            .join(format!("invite-approval-boundary-{}", random_id()));
        std::fs::create_dir_all(&directory).unwrap();
        let approved_path = directory
            .join("RoomAdmission")
            .join(format!("{}.approved.json", invite.room_id()));
        let admission = Arc::new(Admission::load(&directory, invite.clone(), host).unwrap());
        let member = Member {
            structured_calls: true,
            name: "Guest".into(),
            address: SecretKey::generate().public().into(),
            presence: Default::default(),
            contact: None,
        };
        let clock = Arc::new(AtomicU64::new(expires - 1));
        let advancing_clock = clock.clone();
        let (internal, mut events) = mpsc::channel(8);
        let authorization = tokio::spawn(async move {
            admission
                .authorize_with_clock(&member, None, &invite, &internal, || {
                    clock.load(Ordering::SeqCst)
                })
                .await
        });
        let Some(InternalRoomEvent::AdmissionRequested { decision, .. }) = events.recv().await
        else {
            panic!("Expected approval request");
        };
        advancing_clock.store(expires, Ordering::SeqCst);
        decision.send(true).unwrap();
        let error = authorization.await.unwrap().unwrap_err();
        assert_eq!(
            error.downcast_ref(),
            Some(&AdmissionFailure::InvitationExpired)
        );
        assert!(!approved_path.exists());
    }

    pub(crate) fn permits_bind_host_room_member_version_signature_and_expiration() {
        let host = SecretKey::generate();
        let member = SecretKey::generate().public();
        let invite = Invite::create(host.public().into(), "a".repeat(43), &host).unwrap();
        let permit = Permit::issue(&invite, &host, member);
        permit.verify(&invite, member).unwrap();
        let mut future = Permit::issue_at(&invite, &host, member, timestamp() + 600);
        assert_eq!(
            future.verify(&invite, member).unwrap_err().downcast_ref(),
            Some(&AdmissionFailure::PermitFromFuture)
        );
        future.signature = URL_SAFE_NO_PAD.encode([0; 64]);
        assert_eq!(
            future.verify(&invite, member).unwrap_err().downcast_ref(),
            Some(&AdmissionFailure::PermitInvalid)
        );
        let past = timestamp() - 30 * 86_400;
        let historical = Permit::issue_at(&invite, &host, member, past);
        historical.verify(&invite, member).unwrap();
        assert!(historical.verify(&invite, host.public()).is_err());
        let separate = Invite::create(host.public().into(), "c".repeat(43), &host).unwrap();
        assert!(historical.verify(&separate, member).is_err());
        let mut tampered = historical.clone();
        tampered.issued -= 1;
        tampered.expires -= 1;
        assert!(tampered.verify(&invite, member).is_err());
        let mut short_lease = historical.clone();
        short_lease.expires -= 1;
        short_lease.signature =
            URL_SAFE_NO_PAD.encode(host.sign(&short_lease.signed_bytes()).to_bytes());
        assert!(short_lease.verify(&invite, member).is_err());
        let private = Invite::create_private_call(
            host.public().into(),
            invite.secret.clone(),
            &host,
            BTreeSet::from([member]),
        )
        .unwrap();
        assert!(
            Permit::issue_at(&private, &host, member, past)
                .verify(&private, member)
                .is_err()
        );
        assert!(historical.verify(&private, member).is_err());
        assert!(
            Invite::parse(
                &invite
                    .encode()
                    .unwrap()
                    .replacen("campfire:", "campfire1:", 1)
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

    pub(crate) async fn membership_survives_reissue_but_respects_revocation_and_observer_identity()
    {
        let host = SecretKey::generate();
        let guest = SecretKey::generate().public();
        let witness = SecretKey::generate();
        let member = Member {
            structured_calls: true,
            name: "Guest".into(),
            address: guest.into(),
            presence: Default::default(),
            contact: None,
        };
        let (internal, mut events) = mpsc::channel(8);
        let root = crate::storage::test_fixture_root().join(format!("membership-{}", random_id()));
        let mut original = Invite::create(host.public().into(), "c".repeat(43), &host).unwrap();
        let past = timestamp() - 30 * 86_400;
        original
            .enable_automatic_admission(&host, super::super::InvitationLifetime::OneHour)
            .unwrap();
        original
            .renew_at(&host, super::super::InvitationLifetime::OneHour, past)
            .unwrap();
        let historical = Permit::issue_at(&original, &host, guest, past);
        let mut later = original.clone();
        later
            .renew_at(
                &host,
                super::super::InvitationLifetime::OneHour,
                past + 86_400,
            )
            .unwrap();
        let creator = root.join("creator");
        let observer = root.join("observer");
        let restored = Admission::load(&creator, later.clone(), host.clone()).unwrap();
        assert!(restored.grant_for_returning_peer(guest).is_none());
        assert!(
            restored
                .authorize(&member, Some(&historical), &original, &internal)
                .await
                .unwrap()
                .is_none()
        );
        let restored = Admission::load(&creator, later.clone(), host).unwrap();
        assert!(restored.grant_for_returning_peer(guest).is_some());
        restored
            .authorize(&member, None, &original, &internal)
            .await
            .unwrap();
        let policy = Admission::load(&observer, original.clone(), witness.clone()).unwrap();
        policy.remember_witnessed_member(guest).unwrap();
        let policy = Admission::load(&observer, later.clone(), witness).unwrap();
        policy
            .authorize(&member, None, &original, &internal)
            .await
            .unwrap();
        let other_profile = Admission::load(&observer, later, SecretKey::generate()).unwrap();
        assert!(!other_profile.witnessed_member(&guest));
        assert!(
            other_profile
                .authorize(&member, None, &original, &internal)
                .await
                .is_err()
        );

        let denied = restored.set_access(guest, "Guest", true).unwrap();
        policy.access.apply(denied).unwrap();
        assert!(restored.grant_for_returning_peer(guest).is_none());
        for endpoint in [&restored, &policy] {
            for proof in [None, Some(&historical)] {
                let error = endpoint
                    .authorize(&member, proof, &original, &internal)
                    .await
                    .unwrap_err();
                assert_eq!(
                    error.downcast_ref::<AdmissionFailure>(),
                    Some(&AdmissionFailure::AccessRevoked)
                );
            }
        }
        let allowed = restored.set_access(guest, "Guest", false).unwrap();
        policy.access.apply(allowed).unwrap();
        restored
            .authorize(&member, Some(&historical), &original, &internal)
            .await
            .unwrap();
        policy
            .authorize(&member, None, &original, &internal)
            .await
            .unwrap();
        assert!(
            events.try_recv().is_err(),
            "a returning key must not ask for approval"
        );
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod delegation_tests;
