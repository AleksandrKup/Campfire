//! Preferences for binding the shared UDP endpoint, and a read model of its status.

pub mod binding;
pub mod upnp;

use crate::session::QueueUnavailable;
use binding::{AdapterFailure, ProfileBindingFailure};
use serde::{Deserialize, Serialize};
use std::{fmt, net::SocketAddrV4};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adapter {
    pub id: String,
    pub name: String,
}

impl fmt::Display for Adapter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub bypass_vpn: bool,
    pub adapter: Option<Adapter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mapping {
    Waiting,
    Active(SocketAddrV4),
    Unavailable(upnp::MappingFailure),
}

/// Adapter selected for this running endpoint. Preferences may already have changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ActiveAdapter {
    #[default]
    Disabled,
    Bound(String),
    Failed(AdapterFailure),
}

/// Current publication of the shared endpoint's local IPv4 address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LocalEndpoint {
    #[default]
    Unpublished,
    Bound(SocketAddrV4),
    Failed(ProfileBindingFailure),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub local: LocalEndpoint,
    pub mapping: Option<Mapping>,
    pub adapter: ActiveAdapter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Refresh,
    Save(Preferences),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Refreshed {
        adapters: Result<Vec<Adapter>, AdapterFailure>,
        route: Route,
    },
    /// The running endpoint published a new route while the settings panel could be open.
    RouteChanged(Route),
    Saved(Preferences),
    SaveFailed,
}

pub trait Workspace {
    fn request_network_settings(&mut self, request: Request) -> Result<(), QueueUnavailable>;
}
