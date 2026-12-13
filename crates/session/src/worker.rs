//! Bounded transport between the desktop caller and the sole session worker.
use crate::event_signal::WorkspaceEventSignal;
use campfire_application::{
    contacts,
    room::RoomEvent,
    session::{EventSignal, QueueUnavailable},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub struct Worker<Command> {
    commands: SyncSender<Command>,
    room_events: Receiver<RoomEvent>,
    contact_events: Receiver<contacts::Event>,
    event_signal: Arc<WorkspaceEventSignal>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl<Command: Send + 'static> Worker<Command> {
    pub fn start(
        run: impl FnOnce(Receiver<Command>, Output<RoomEvent>, Output<contacts::Event>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (commands, requests) = mpsc::sync_channel(16);
        let (room_sender, room_events) = mpsc::sync_channel(64);
        let (contact_sender, contact_events) = mpsc::sync_channel(64);
        let stopping = Arc::new(AtomicBool::new(false));
        let event_signal = Arc::new(WorkspaceEventSignal::default());
        let room_output = Output {
            sender: room_sender,
            stopping: stopping.clone(),
            event_signal: event_signal.clone(),
        };
        let contact_output = Output {
            sender: contact_sender,
            stopping: stopping.clone(),
            event_signal: event_signal.clone(),
        };
        let worker = thread::Builder::new()
            .name("campfire-room-workspace".into())
            .spawn(move || run(requests, room_output, contact_output))?;
        Ok(Self {
            commands,
            room_events,
            contact_events,
            event_signal,
            stopping,
            worker: Some(worker),
        })
    }

    pub fn try_send(&self, command: Command) -> Result<(), QueueUnavailable> {
        self.commands
            .try_send(command)
            .map_err(|error| match error {
                TrySendError::Full(_) => QueueUnavailable::Full,
                TrySendError::Disconnected(_) => QueueUnavailable::Closed,
            })
    }

    pub fn room_event(&self) -> Option<RoomEvent> {
        self.room_events.try_recv().ok()
    }

    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn wait_for_room_event(
        &self,
        timeout: Duration,
    ) -> Result<RoomEvent, mpsc::RecvTimeoutError> {
        self.room_events.recv_timeout(timeout)
    }

    pub fn contact_event(&self) -> Option<contacts::Event> {
        self.contact_events.try_recv().ok()
    }

    pub fn event_signal(&self) -> Arc<dyn EventSignal> {
        self.event_signal.clone()
    }
}

impl<Command> Drop for Worker<Command> {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub struct Output<Event> {
    sender: SyncSender<Event>,
    stopping: Arc<AtomicBool>,
    event_signal: Arc<WorkspaceEventSignal>,
}

impl<Event> Output<Event> {
    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    /// Notify the window about a state change carried by a watch channel.
    pub(crate) fn wake(&self) {
        self.event_signal.event_queued();
    }

    pub fn send(&self, mut event: Event) {
        while !self.stopping() {
            match self.sender.try_send(event) {
                Ok(()) => {
                    self.wake();
                    return;
                }
                Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(waiting)) => {
                    event = waiting;
                    thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }
}
