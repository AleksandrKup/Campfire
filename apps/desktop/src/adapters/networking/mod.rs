pub(crate) mod binding;
pub(crate) mod contacts;
pub(crate) mod errors;
mod event_queue;
pub(crate) mod files;
mod framing;
pub(crate) mod mode;
#[cfg(test)]
pub(crate) mod reconnect_fixture;
pub(crate) mod room;
pub(crate) mod room_workspace;
mod router_mapping;
pub(crate) mod shared_endpoint;
#[cfg(test)]
pub(crate) mod udp_fixture;
#[cfg(all(test, windows))]
mod udp_source_retry_tests;

pub(crate) mod connection_status;
pub(crate) mod vpn_bypass;

pub(crate) mod desktop;
