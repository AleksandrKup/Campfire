//! Reasons for failing to enter a room or change its admission policy.

use std::{error::Error, fmt};

/// A reason suitable for presentation. Neither peer-provided text nor key material crosses the port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionFailure {
    Rejected,
    AwaitingApproval,
    AccessRevoked,
    StaleAccessDecision,
    InvitationExpired,
    InvitationFromFuture,
    InvitationInvalid,
    InvitationSignatureInvalid,
    InvitationIndirectRoute,
    InvitationWrongRoom,
    InvitationSuperseded,
    InvitationCreatorOnly,
    CannotPrepareInvitation,
    InvitationPrefix,
    InvitationIncomplete,
    InvitationTooLong,
    PrivateCallNotInvited,
    PermitInvalid,
    PermitExpired,
    PermitFromFuture,
    AuthorityUnavailable,
    AuthorityChanged,
    AuthorityExpired,
    AuthorityRevoked,
    PrivateCallDelegation,
    AccessCreatorOnly,
    CreatorCannotRevokeSelf,
    DelegationCreatorOnly,
    PinsCreatorOnly,
    ProtocolMismatch,
    IdentityMismatch,
    InvalidPolicy,
    LocalPolicyUnreadable,
    LocalPolicyInvalid,
    LocalPolicyNewerVersion,
    ClosedBeforeApproval,
}

impl fmt::Display for AdmissionFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "room admission: {self:?}")
    }
}

impl Error for AdmissionFailure {}
