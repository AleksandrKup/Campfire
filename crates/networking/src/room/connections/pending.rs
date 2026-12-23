use super::{Arc, Endpoint, EndpointAddr, Handshake, InternalRoomEvent, mpsc};
use std::collections::HashMap;
use tokio::task::JoinHandle;

#[derive(Clone, Default)]
pub(in crate::room) struct AttemptId(Arc<AttemptProgress>);

#[derive(Default)]
struct AttemptProgress {
    #[cfg(feature = "test-support")]
    phase: std::sync::Mutex<SetupPhase>,
}

#[cfg(feature = "test-support")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::room) enum SetupPhase {
    #[default]
    Transport,
    ControlStream,
    SendHello,
    ReceiveHello,
    Admission,
    ActorQueue,
    ConfirmRoster,
    ActorAcceptance,
}

#[cfg(feature = "test-support")]
impl AttemptId {
    pub(in crate::room) fn enter(&self, phase: SetupPhase) {
        *self.0.phase.lock().unwrap() = phase;
    }

    pub(super) fn phase(&self) -> SetupPhase {
        *self.0.phase.lock().unwrap()
    }
}

struct Pending {
    identity: AttemptId,
    worker: JoinHandle<()>,
}

#[derive(Default)]
pub(in crate::room) struct PendingConnections {
    active: HashMap<String, Pending>,
    #[cfg(feature = "test-support")]
    pub(in crate::room) fixture_listen_only: bool,
    #[cfg(feature = "test-support")]
    blocked_fixture_peer: Option<iroh::PublicKey>,
}

impl PendingConnections {
    pub(in crate::room) fn contains(&self, peer: &str) -> bool {
        self.active.contains_key(peer)
    }

    pub(in crate::room) fn len(&self) -> usize {
        self.active.len()
    }

    pub(in crate::room) fn connect(
        &mut self,
        endpoint: Endpoint,
        address: EndpointAddr,
        hello: Handshake,
        internal: mpsc::Sender<InternalRoomEvent>,
        admission: Arc<super::super::admission::Admission>,
    ) {
        #[cfg(feature = "test-support")]
        if self.fixture_listen_only || self.blocked_fixture_peer == Some(address.id) {
            return;
        }
        let peer = address.id.to_string();
        if self.contains(&peer) {
            return;
        }
        let identity = AttemptId::default();
        let worker = super::connect_to_member(
            endpoint,
            address,
            hello,
            internal,
            admission,
            identity.clone(),
        );
        self.active.insert(peer, Pending { identity, worker });
    }

    pub(in crate::room) fn is_current(&self, peer: &str, identity: &AttemptId) -> bool {
        self.active
            .get(peer)
            .is_some_and(|pending| Arc::ptr_eq(&pending.identity.0, &identity.0))
    }

    pub(in crate::room) fn complete(&mut self, peer: &str, identity: &AttemptId) -> bool {
        if !self.is_current(peer, identity) {
            return false;
        }
        // Accepted setup must finish spawning its reader/writer. Dropping this
        // handle detaches that final step; only obsolete attempts are aborted.
        self.active.remove(peer);
        true
    }

    pub(in crate::room) fn cancel_all(&mut self) {
        for (_, pending) in self.active.drain() {
            pending.worker.abort();
        }
    }

    #[cfg(feature = "test-support")]
    pub(in crate::room) fn block_fixture_dial_to(&mut self, peer: iroh::PublicKey) {
        self.blocked_fixture_peer = Some(peer);
    }

    #[cfg(feature = "test-support")]
    pub(in crate::room) fn fixture_phases(&self) -> Vec<SetupPhase> {
        let mut phases: Vec<_> = self
            .active
            .values()
            .map(|pending| pending.identity.phase())
            .collect();
        phases.sort_by_key(|phase| *phase as u8);
        phases
    }
}

impl Drop for PendingConnections {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::sync::oneshot;

    struct Finished(Option<oneshot::Sender<()>>);
    impl Drop for Finished {
        fn drop(&mut self) {
            if let Some(sender) = self.0.take() {
                let _ = sender.send(());
            }
        }
    }

    fn waiting() -> (
        Pending,
        oneshot::Receiver<()>,
        oneshot::Receiver<()>,
        oneshot::Sender<()>,
    ) {
        let (started, ready) = oneshot::channel();
        let (finished, closed) = oneshot::channel();
        let (release, released) = oneshot::channel();
        let worker = tokio::spawn(async move {
            let _finished = Finished(Some(finished));
            let _ = started.send(());
            let _ = released.await;
        });
        (
            Pending {
                identity: AttemptId::default(),
                worker,
            },
            ready,
            closed,
            release,
        )
    }

    pub(crate) async fn stale_completion_cannot_remove_a_replacement_and_acceptance_does_not_abort_setup()
     {
        let mut attempts = PendingConnections::default();
        let (old, ready, closed, _release) = waiting();
        let obsolete = old.identity.clone();
        obsolete.enter(SetupPhase::ReceiveHello);
        attempts.active.insert("peer".into(), old);
        ready.await.unwrap();
        attempts.cancel_all();
        tokio::time::timeout(Duration::from_secs(1), closed)
            .await
            .unwrap()
            .unwrap();
        let (new, ready, mut closed, release) = waiting();
        let current = new.identity.clone();
        attempts.active.insert("peer".into(), new);
        ready.await.unwrap();
        obsolete.enter(SetupPhase::ActorAcceptance);
        assert_eq!(attempts.fixture_phases(), vec![SetupPhase::Transport]);
        assert!(!attempts.complete("peer", &obsolete));
        assert!(attempts.contains("peer"));
        assert_eq!(attempts.len(), 1);
        assert!(attempts.complete("peer", &current));
        assert!(matches!(
            closed.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(1), closed)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(attempts.len(), 0);
    }

    pub(crate) async fn leaving_the_room_cancels_every_unaccepted_worker() {
        let mut attempts = PendingConnections::default();
        let mut stopped = Vec::new();
        let mut releases = Vec::new();
        for peer in ["first", "second", "third"] {
            let (pending, ready, closed, release) = waiting();
            attempts.active.insert(peer.into(), pending);
            ready.await.unwrap();
            stopped.push(closed);
            releases.push(release);
        }
        drop(attempts);
        for closed in stopped {
            tokio::time::timeout(Duration::from_secs(1), closed)
                .await
                .unwrap()
                .unwrap();
        }
        drop(releases);
    }
}
