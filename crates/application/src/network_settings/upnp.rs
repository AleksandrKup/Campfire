//! Outcomes of acquiring and renewing the external UDP port on the router.

use super::binding::AdapterFailure;
use std::{error::Error, fmt};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MappingFailure {
    Open(MappingReason),
    Renew(MappingReason),
}

/// A router or local route failure. Unrecognized UPnP faults carry their numeric code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MappingReason {
    NoIpv4Socket,
    Adapter(AdapterFailure),
    DefaultRouteUnavailable,
    UnsupportedRoute,
    NoGatewayIpv4,
    NoAdapterIpv4,
    DiscoveryTimedOut,
    DiscoveryFailed,
    NoWanService,
    TemporaryLeaseUnsupported,
    ExternalIp(RequestFailure),
    PortRequest(RequestFailure),
    ExternalIpv4Unavailable,
    ExternalIpv4NotPublic,
    NoPortsAvailable,
    PortInUse,
    SamePortRequired,
    ZeroExternalPort,
}

/// An error returned by a request to a WAN service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestFailure {
    TimedOut,
    NotAuthorized,
    InvalidResponse,
    RequestRejected(u16),
    UnsupportedAction,
    RequestFailed,
}

impl fmt::Display for MappingReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl Error for MappingReason {}
