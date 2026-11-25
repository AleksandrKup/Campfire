//! Connect transport services to the desktop workspace and screen controls.

#[cfg(test)]
pub(crate) use campfire_networking::udp_fixture;
pub(crate) use campfire_networking::{contacts, files, mode, room, vpn_bypass};
pub(crate) mod room_workspace;
mod share;
