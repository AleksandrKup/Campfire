use std::{
    sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    thread,
    time::Duration,
};
use tokio::sync::{mpsc, watch};

const PENDING_EVENTS: usize = 128;
const READY_EVENTS: usize = 64;

pub(super) fn channel<Event: Send + 'static>(
    shutdown: watch::Receiver<bool>,
    mut prepare: impl FnMut(&mut Event) -> Option<Event> + Send + 'static,
) -> (mpsc::Sender<Event>, Receiver<Event>) {
    let (sender, mut pending) = mpsc::channel(PENDING_EVENTS);
    let (ready, receiver) = sync_channel(READY_EVENTS);
    thread::spawn(move || {
        while let Some(mut event) = pending.blocking_recv() {
            let follow_up = prepare(&mut event);
            deliver(&ready, &shutdown, event);
            if let Some(event) = follow_up {
                deliver(&ready, &shutdown, event);
            }
        }
    });
    (sender, receiver)
}

fn deliver<Event>(ready: &SyncSender<Event>, shutdown: &watch::Receiver<bool>, mut event: Event) {
    loop {
        match ready.try_send(event) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => return,
            Err(TrySendError::Full(waiting)) => {
                if *shutdown.borrow() {
                    return;
                }
                event = waiting;
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;
    use std::time::Instant;

    pub(crate) fn applies_backpressure_and_can_shut_down_with_a_full_queue() {
        let (stop, shutdown) = watch::channel(false);
        let (pending, ready) = channel(shutdown, |_| None);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline);
            if pending.try_send(1u8).is_err() {
                thread::sleep(Duration::from_millis(10));
                if pending.capacity() == 0 {
                    break;
                }
            }
        }
        stop.send_replace(true);
        drop(pending);
        let mut count = 0;
        while ready.recv_timeout(Duration::from_secs(2)).is_ok() {
            count += 1;
        }
        assert!(count <= READY_EVENTS + PENDING_EVENTS + 1);
        assert!(matches!(
            ready.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }
}
