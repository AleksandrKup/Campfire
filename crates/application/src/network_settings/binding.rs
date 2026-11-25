//! Causes reported when opening a profile's room or contacts endpoint.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceKind {
    Room,
    Contacts,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileBindingFailure {
    pub service: ServiceKind,
    pub reason: BindingReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingReason {
    Adapter(AdapterFailure),
    StartFailed,
    AdapterQuicUnavailable,
    SavedPortsUnreadable,
    AdapterPortsUnavailable,
    SavedPortsUnavailable,
    SavePortsFailed,
    SharedPortUnavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdapterFailure {
    UnsupportedPlatform,
    SelectionRequired,
    /// Display name of the physical adapter selected in this profile.
    Unavailable(String),
    ReadInterfacesFailed,
    ReadAddressesFailed,
}

impl fmt::Display for ProfileBindingFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?} endpoint: {:?}", self.service, self.reason)
    }
}

impl std::error::Error for ProfileBindingFailure {}

impl fmt::Display for AdapterFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for AdapterFailure {}
