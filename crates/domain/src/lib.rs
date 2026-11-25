//! Domain rules shared by Campfire's desktop and transport layers.

pub mod calls;
pub mod chat;
pub mod profile;
pub mod voice_channels;

#[cfg(test)]
use calls as call_states;
