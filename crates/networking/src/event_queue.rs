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
    dispatch(move |mut event, ready| {
        let follow_up = prepare(&mut event);
        deliver(ready, &shutdown, event);
        if let Some(event) = follow_up {
            deliver(ready, &shutdown, event);
        }
    })
}

pub(super) fn dispatch<Event: Send + 'static>(
    mut handle: impl FnMut(Event, &SyncSender<Event>) + Send + 'static,
) -> (mpsc::Sender<Event>, Receiver<Event>) {
    let (sender, mut pending) = mpsc::channel(PENDING_EVENTS);
    let (ready, receiver) = sync_channel(READY_EVENTS);
    thread::spawn(move || {
        while let Some(event) = pending.blocking_recv() {
            handle(event, &ready);
        }
    });
    (sender, receiver)
}

pub(super) fn deliver<Event>(
    ready: &SyncSender<Event>,
    shutdown: &watch::Receiver<bool>,
    event: Event,
) {
    deliver_until(ready, event, || {
        *shutdown.borrow() || shutdown.has_changed().is_err()
    });
}

pub(super) fn deliver_until<Event>(
    ready: &SyncSender<Event>,
    mut event: Event,
    stop: impl Fn() -> bool,
) {
    loop {
        match ready.try_send(event) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => return,
            Err(TrySendError::Full(waiting)) => {
                // The owner can disappear without sending an explicit stop (e.g. a
                // failed connection setup). Never strand a full queue in that case.
                if stop() {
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
        let (owner, orphaned) = watch::channel(false);
        let (full, buffered) = sync_channel(1);
        full.send(1).unwrap();
        let (finished, completion) = sync_channel(1);
        let worker = thread::spawn(move || {
            deliver(&full, &orphaned, 2);
            let _ = finished.send(());
        });
        drop(owner);
        completion
            .recv_timeout(Duration::from_secs(2))
            .expect("lost stop sender must release the blocked bridge");
        worker.join().unwrap();
        assert_eq!(buffered.recv().unwrap(), 1);
        assert!(buffered.try_recv().is_err());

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
