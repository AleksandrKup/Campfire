//! An invitation is an ephemeral capability, never a room invite or a saved setting.
use std::fmt;
use zeroize::Zeroizing;

#[derive(Clone, Default)]
pub struct Invitation(Zeroizing<String>);

impl Invitation {
    pub fn from_input(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Invitation {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("Invitation([redacted])")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Send,
    Receive,
}

pub enum Request {
    Offer,
    Connect(Invitation),
    Confirm {
        transaction: u64,
        allow_microphone: bool,
    },
    Cancel,
    RecoverHere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    InvalidInvitation,
    Expired,
    Unreachable,
    SameDevice,
    Cancelled,
    Busy,
    DifferentProfile,
    NotReady,
    Storage,
    InvalidProfile,
    Interrupted,
}

#[derive(Clone)]
pub enum Event {
    Offered(Invitation),
    Compare {
        transaction: u64,
        role: Role,
        code: String,
    },
    Transferring,
    Failed(Failure),
    /// The profile owner has finished the journal. Both endpoints must be
    /// closed before starting the new instance with its new network identity.
    Restart,
}
