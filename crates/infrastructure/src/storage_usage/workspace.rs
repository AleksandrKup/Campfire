use super::{LocalCopy, remove_copy, scan};
use campfire_application::{
    session::{QueueUnavailable, SessionId},
    storage::{self, Copy, CopyId, Error, Event, Inventory, Request, Totals},
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    thread::{self, JoinHandle},
};

/// One background reader and remover with ownership of the latest inventory.
pub struct Workspace {
    commands: Option<SyncSender<Request>>,
    events: Receiver<Event>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    busy: bool,
}

impl Workspace {
    pub fn start(root: PathBuf) -> io::Result<Self> {
        let (commands, requests) = mpsc::sync_channel(1);
        let (output, events) = mpsc::sync_channel(1);
        let stopping = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&stopping);
        let worker = thread::Builder::new()
            .name("campfire-storage-usage".into())
            .spawn(move || run(&root, &cancelled, requests, output))?;
        Ok(Self {
            commands: Some(commands),
            events,
            stopping,
            worker: Some(worker),
            busy: false,
        })
    }
}

impl storage::Workspace for Workspace {
    fn submit(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        if self.busy {
            return Err(QueueUnavailable::Full);
        }
        self.commands
            .as_ref()
            .ok_or(QueueUnavailable::Closed)?
            .try_send(request)
            .map_err(|error| match error {
                TrySendError::Full(_) => QueueUnavailable::Full,
                TrySendError::Disconnected(_) => QueueUnavailable::Closed,
            })?;
        self.busy = true;
        Ok(())
    }

    fn poll(&mut self) -> Option<Event> {
        if !self.busy {
            return None;
        }
        let result = match self.events.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Event::Failed(Error::WorkerStopped),
        };
        self.busy = false;
        Some(result)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        self.commands.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Scan {
    id: SessionId,
    copies: Vec<LocalCopy>,
}

fn run(
    root: &Path,
    cancelled: &AtomicBool,
    requests: Receiver<Request>,
    output: SyncSender<Event>,
) {
    let mut last_scan = None;
    while let Ok(request) = requests.recv() {
        let event = match request {
            Request::Scan => scan_inventory(root, cancelled, &mut last_scan),
            Request::Remove(id) => remove(root, &mut last_scan, id),
        };
        if output.send(event).is_err() {
            break;
        }
    }
}

fn scan_inventory(root: &Path, cancelled: &AtomicBool, last_scan: &mut Option<Scan>) -> Event {
    let usage = match scan(root, cancelled) {
        Ok(usage) => usage,
        Err(error) => {
            eprintln!("storage scan: {error:#}");
            return Event::Failed(Error::Scan);
        }
    };
    let id = SessionId::unique();
    let copies = usage
        .copies
        .iter()
        .enumerate()
        .map(|(position, copy)| Copy {
            id: CopyId { scan: id, position },
            attachment_id: copy.attachment_id.clone(),
            file_name: copy.name.clone(),
            bytes: copy.size(),
            partial: copy.is_partial(),
        })
        .collect();
    *last_scan = Some(Scan {
        id,
        copies: usage.copies,
    });
    Event::Scanned(Inventory {
        categories: usage.categories.map(|category| Totals {
            bytes: category.bytes,
            files: category.files,
        }),
        copies,
        skipped: usage.skipped,
        incomplete: usage.incomplete,
    })
}

fn remove(root: &Path, last_scan: &mut Option<Scan>, id: CopyId) -> Event {
    let Some(copy) = last_scan
        .as_ref()
        .filter(|scan| scan.id == id.scan)
        .and_then(|scan| scan.copies.get(id.position))
    else {
        return Event::Failed(Error::StaleCopy);
    };
    if let Err(error) = remove_copy(root, copy) {
        eprintln!("storage remove: {error:#}");
        return Event::Failed(Error::Remove);
    }
    let event = Event::Removed {
        attachment_id: copy.attachment_id.clone(),
        bytes: copy.size(),
        partial: copy.is_partial(),
    };
    *last_scan = None;
    event
}
