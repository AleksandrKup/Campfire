//! Localized labels for room voice controls.

#[derive(Clone, Copy)]
pub struct VoiceCopy {
    pub channels: [&'static str; 3],
    pub leave: &'static str,
    pub microphone: &'static str,
    pub sound: &'static str,
}
