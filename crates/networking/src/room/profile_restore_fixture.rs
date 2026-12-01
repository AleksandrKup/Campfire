//! Signed room policies for the desktop profile restore fixtures.

use super::{AccessDecision, AdmissionDelegation, Invite, access, delegations};
use anyhow::Result;
use iroh::{PublicKey, SecretKey};
use std::path::Path;

pub struct AccessStore(access::AccessStore);

impl AccessStore {
    pub fn load(settings: &Path, invite: &Invite) -> Result<Self> {
        access::AccessStore::load(settings, invite).map(Self)
    }

    pub fn set(
        &self,
        authority: &SecretKey,
        member: PublicKey,
        name: &str,
        revoked: bool,
    ) -> Result<AccessDecision> {
        self.0.set(authority, member, name, revoked)
    }

    pub fn is_revoked(&self, member: PublicKey) -> bool {
        self.0.is_revoked(member)
    }

    pub fn decision(&self, member: PublicKey) -> Option<AccessDecision> {
        self.0.decision(member)
    }
}

pub struct Delegations(delegations::Delegations);

impl Delegations {
    pub fn load(settings: &Path, invite: &Invite) -> Result<Self> {
        delegations::Delegations::load(settings, invite).map(Self)
    }

    pub fn set(
        &self,
        authority: &SecretKey,
        member: PublicKey,
        name: &str,
        may_admit: bool,
    ) -> Result<AdmissionDelegation> {
        self.0.set(authority, member, name, may_admit)
    }

    pub fn decision(&self, member: PublicKey) -> Option<AdmissionDelegation> {
        self.0.decision(member)
    }
}
