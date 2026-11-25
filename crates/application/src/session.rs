//! Bounded, nonblocking control ports for room and contact sessions.

use std::{error::Error, fmt, future::Future, path::Path, pin::Pin};
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
pub enum Identity {
    Room,
    Contacts,
}

/// Storage for the two identities of a portable profile.
pub trait IdentityStore: Send + Sync {
    fn load_or_create(
        &self,
        directory: &Path,
        identity: Identity,
    ) -> Result<Zeroizing<[u8; 32]>, Box<dyn Error + Send + Sync>>;
}

/// Process-local identity for rejecting asynchronous results from a replaced session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionId(u64);

impl SessionId {
    pub fn unique() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueUnavailable {
    Full,
    Closed,
}

impl fmt::Display for QueueUnavailable {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(match self {
            Self::Full => "no available capacity",
            Self::Closed => "channel closed",
        })
    }
}

impl std::error::Error for QueueUnavailable {}

pub trait CommandSink<Command> {
    fn try_send(&self, command: Command) -> Result<(), QueueUnavailable>;

    /// Build a command only after a slot has been reserved.
    fn try_send_with(&self, build: &mut dyn FnMut() -> Command) -> Result<(), QueueUnavailable>;
}

pub trait EventSource<Event> {
    /// Return the next control event without waiting.
    fn try_event(&self) -> Option<Event>;
}

pub type NextEvent<'listener> = Pin<Box<dyn Future<Output = ()> + Send + 'listener>>;

/// A coalesced wake for the single consumer of a workspace's event queues.
pub trait EventSignal: Send + Sync {
    fn next(&self) -> NextEvent<'_>;

    /// Allow new producers to signal before the consumer drains the queues.
    fn begin_drain(&self);
}
