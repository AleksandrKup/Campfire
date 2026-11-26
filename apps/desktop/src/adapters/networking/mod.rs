//! Connect transport services to the desktop workspace and screen controls.

#[cfg(test)]
pub(crate) use campfire_networking::udp_fixture;
#[cfg(all(test, windows))]
pub(crate) use campfire_networking::{connection_status, mode};
#[cfg(test)]
pub(crate) use campfire_networking::{files, room};
pub(crate) mod room_workspace;
