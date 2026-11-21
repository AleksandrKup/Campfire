use super::{AccessDecision, AdmissionDelegation, access, delegations};
use anyhow::Result;
use std::path::{Path, PathBuf};

pub(crate) struct ProfilePolicies {
    access: Vec<(PathBuf, Vec<AccessDecision>)>,
    delegations: Vec<(PathBuf, Vec<AdmissionDelegation>)>,
}

impl ProfilePolicies {
    pub(crate) fn prepare(
        directory: &Path,
        access: &[AccessDecision],
        delegations: &[AdmissionDelegation],
    ) -> Result<Self> {
        Ok(Self {
            access: access::merge_profile_access(directory, access)?,
            delegations: delegations::merge_profile_delegations(directory, delegations)?,
        })
    }

    pub(crate) fn write(self) -> Result<()> {
        for (path, decisions) in self.access {
            access::write_access_file(&path, decisions)?;
        }
        for (path, decisions) in self.delegations {
            delegations::write_delegation_file(&path, decisions)?;
        }
        Ok(())
    }
}
