use iroh::endpoint::{ConnectError, ConnectingError, ConnectionError};
use std::{
    sync::{Arc, Condvar, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::runtime::Id;

type Outcome = (&'static str, Option<u64>);

fn quic(error: &ConnectionError) -> Outcome {
    match error {
        ConnectionError::ConnectionClosed(close) => {
            ("peer-transport-close", Some(close.error_code.into()))
        }
        ConnectionError::ApplicationClosed(close) => (
            "peer-application-close",
            Some(close.error_code.into_inner()),
        ),
        ConnectionError::TransportError(error) => {
            ("local-transport-error", Some(error.code.into()))
        }
        ConnectionError::TimedOut => ("quic-timeout", None),
        ConnectionError::LocallyClosed => ("locally-closed", None),
        ConnectionError::Reset => ("stateless-reset", None),
        _ => ("other-quic-error", None),
    }
}

pub(in crate::networking::room) fn incoming(error: &ConnectingError) -> Outcome {
    match error {
        ConnectingError::ConnectionError { source, .. } => quic(source),
        ConnectingError::HandshakeFailure { .. } => ("identity-handshake-error", None),
        _ => ("other-connecting-error", None),
    }
}

pub(in crate::networking::room) fn outgoing(error: &anyhow::Error) -> Outcome {
    if error.is::<tokio::time::error::Elapsed>() {
        return ("campfire-connect-deadline", None);
    }
    match error.downcast_ref::<ConnectError>() {
        Some(ConnectError::Connection { source, .. }) => quic(source),
        Some(ConnectError::Connecting { source, .. }) => incoming(source),
        Some(ConnectError::Connect { .. }) => ("connect-setup-error", None),
        _ => ("other-outgoing-error", None),
    }
}

static ACTIVE: Mutex<Weak<Pair>> = Mutex::new(Weak::new());

#[derive(Default)]
struct Progress {
    started: [usize; 2],
    first_ended: [bool; 2],
    sealed: bool,
}

pub(in crate::networking::room) struct Pair {
    runtimes: [Id; 2],
    start: Instant,
    progress: Mutex<Progress>,
    changed: Condvar,
}

impl Pair {
    pub(in crate::networking::room) fn begin(host: Id, guest: Id) -> Arc<Self> {
        let pair = Arc::new(Self {
            runtimes: [host, guest],
            start: Instant::now(),
            progress: Mutex::default(),
            changed: Condvar::new(),
        });
        *ACTIVE.lock().unwrap() = Arc::downgrade(&pair);
        pair
    }

    pub(in crate::networking::room) fn finish(&self, room_failed: bool) {
        let mut progress = self.progress.lock().unwrap();
        if room_failed {
            // Membership and socket samples are already final. Observe the
            // first transport results before fixture teardown can cancel them.
            progress = self
                .changed
                .wait_timeout_while(progress, Duration::from_secs(2), |p| {
                    p.first_ended != [true, true]
                })
                .unwrap()
                .0;
        }
        progress.sealed = true;
        eprintln!(
            "return handshakes host_starts={} guest_starts={} host_first_ended={} guest_first_ended={}",
            progress.started[0],
            progress.started[1],
            progress.first_ended[0],
            progress.first_ended[1]
        );
    }
}

pub(in crate::networking::room) struct Attempt {
    pair: Arc<Pair>,
    side: usize,
    sequence: usize,
    ended: bool,
}

impl Attempt {
    pub(in crate::networking::room) fn start(outgoing: bool) -> Option<Self> {
        let pair = ACTIVE.lock().unwrap().upgrade()?;
        let side = usize::from(!outgoing);
        if tokio::runtime::Handle::try_current().ok()?.id() != pair.runtimes[side] {
            return None;
        }
        let mut progress = pair.progress.lock().unwrap();
        if progress.sealed {
            return None;
        }
        progress.started[side] += 1;
        let sequence = progress.started[side];
        drop(progress);
        let attempt = Self {
            pair,
            side,
            sequence,
            ended: false,
        };
        attempt.print(("started", None));
        Some(attempt)
    }

    fn print(&self, (kind, code): Outcome) {
        let side = ["host-outgoing", "guest-incoming"][self.side];
        eprintln!(
            "return handshake elapsed_ms={} side={side} attempt={} result={kind} code={code:?}",
            self.pair.start.elapsed().as_millis(),
            self.sequence
        );
    }

    fn end(&mut self, outcome: Outcome) {
        self.ended = true;
        let mut progress = self.pair.progress.lock().unwrap();
        if progress.sealed {
            return;
        }
        self.print(outcome);
        if self.sequence == 1 {
            progress.first_ended[self.side] = true;
            self.pair.changed.notify_all();
        }
    }
    pub(in crate::networking::room) fn finish(mut self, outcome: Option<Outcome>) {
        self.end(outcome.unwrap_or(("connected", None)));
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if !self.ended {
            self.end(("future-cancelled", None));
        }
    }
}
