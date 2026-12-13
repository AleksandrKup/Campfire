//! Only typed room records cross the connection. Paths are constructed
//! exclusively from the ID recomputed from the signed invitation.
use super::{AdmissionFailure, Invite, Permit, RoomApprovals, check_policy_version};
use crate::room::discovery::RouteSnapshot;
use anyhow::{Result, ensure};
use iroh::PublicKey;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Membership {
    room: String,
    approvals: RoomApprovals,
    permit: Option<Permit>,
    routes: RouteSnapshot,
}

impl Membership {
    pub fn collect(
        settings: &Path,
        invite: &Invite,
        owner: PublicKey,
        connected: &[crate::room::Member],
    ) -> Result<Self> {
        invite.validate()?;
        invite.ensure_private_call_member(owner)?;
        let room = invite.room_id();
        let directory = settings.join("RoomAdmission");
        let approvals = RoomApprovals::read(&directory, invite, owner)?;
        let permit = match std::fs::read(directory.join(format!("{room}.permit.json"))) {
            Ok(bytes) => serde_json::from_slice::<Permit>(&bytes)
                .ok()
                .filter(|permit| permit.verify(invite, owner).is_ok()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let routes = RouteSnapshot::collect(settings, room.clone(), owner, connected)?;
        Ok(Self {
            room,
            approvals,
            permit,
            routes,
        })
    }

    // A delegated lease can expire between confirmation and the next boot.
    // An expired cache entry is never installed or used to grant access.
    fn current_permit(&self, invite: &Invite, owner: PublicKey) -> Result<Option<&Permit>> {
        let Some(permit) = self.permit.as_ref() else {
            return Ok(None);
        };
        match permit.verify(invite, owner) {
            Ok(()) => Ok(Some(permit)),
            Err(error)
                if error.downcast_ref::<AdmissionFailure>()
                    == Some(&AdmissionFailure::PermitExpired) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    pub fn validate(&self, settings: &Path, invite: &Invite, owner: PublicKey) -> Result<()> {
        invite.validate()?;
        invite.ensure_private_call_member(owner)?;
        ensure!(self.room == invite.room_id(), "Wrong membership");
        check_policy_version(self.approvals.version, 1)?;
        if let Some(witnessed) = &self.approvals.witnessed {
            ensure!(
                witnessed.room == self.room && witnessed.observer == owner,
                "Wrong witness"
            );
        }
        self.current_permit(invite, owner)?;
        // Check the destination before the old client releases the profile.
        // A newer local policy must never be downgraded by an older device.
        RoomApprovals::read(&settings.join("RoomAdmission"), invite, owner)?;
        self.routes.validate(owner)
    }

    pub fn apply(&self, settings: &Path, invite: &Invite, owner: PublicKey) -> Result<()> {
        self.validate(settings, invite, owner)?;
        let room = invite.room_id();
        let directory = settings.join("RoomAdmission");
        std::fs::create_dir_all(&directory)?;
        crate::storage::write_atomically(
            &directory.join(format!("{room}.approved.json")),
            &serde_json::to_vec(&self.approvals)?,
        )?;
        if let Some(permit) = self.current_permit(invite, owner)? {
            crate::storage::write_atomically(
                &directory.join(format!("{room}.permit.json")),
                &serde_json::to_vec(permit)?,
            )?;
        }
        self.routes.merge(settings, room, owner)
    }
}
