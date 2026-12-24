//! A single monotonic start for the welcome fire and seasonal decorations.
use std::time::Instant;

#[derive(Clone)]
pub(in crate::main_window) struct Clock {
    pub(in crate::main_window) start: Option<Instant>,
    #[cfg(windows)]
    pub(in crate::main_window) target: Option<super::motion::Target>,
}

impl From<Option<Instant>> for Clock {
    fn from(start: Option<Instant>) -> Self {
        Self {
            start,
            #[cfg(windows)]
            target: None,
        }
    }
}
