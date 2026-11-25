pub(crate) mod binding;
pub(crate) mod contacts;
pub(crate) mod errors;
mod event_queue;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Retain attachment protocol and transfer state for the pending Iced file controls"
    )
)]
pub(crate) mod files;
mod framing;
pub(crate) mod mode;
#[cfg(test)]
pub(crate) mod reconnect_fixture;
pub(crate) mod room;
pub(crate) mod room_workspace;
mod router_mapping;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Retain connection diagnostics for the pending Iced network settings"
    )
)]
pub(crate) mod shared_endpoint;
#[cfg(test)]
pub(crate) mod udp_fixture;
#[cfg(all(test, windows))]
mod udp_source_retry_tests;

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Network samples remain available for the pending Iced diagnostics screen"
    )
)]
pub(crate) mod connection_status;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Preserve VPN binding while the adapter picker is pending in Iced"
    )
)]
pub(crate) mod vpn_bypass;

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "Room adapters retain file and media controls for upcoming Iced screens"
    )
)]
pub(crate) mod desktop;
