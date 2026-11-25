//! Preferences for binding the shared UDP endpoint, and a read model of its status.

use crate::session::QueueUnavailable;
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
    Unavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub local: Option<SocketAddrV4>,
    pub mapping: Option<Mapping>,
    pub active_adapter: Option<String>,
    pub adapter_unavailable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Refresh,
    Save(Preferences),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Refreshed {
        adapters: Option<Vec<Adapter>>,
        route: Route,
    },
    Saved(Preferences),
    SaveFailed,
}

pub trait Workspace {
    fn request_network_settings(&mut self, request: Request) -> Result<(), QueueUnavailable>;
}
