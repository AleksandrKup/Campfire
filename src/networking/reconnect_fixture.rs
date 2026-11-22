use crate::storage::DataPaths;
use iroh::{EndpointAddr, EndpointId, RelayUrl, TransportAddr};
use serde::Serialize;
use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

const MAX_EVENTS: usize = 8192;
static TRACE: OnceLock<Trace> = OnceLock::new();

struct Trace {
    started: Instant,
    active: AtomicBool,
    next_operation: AtomicU64,
    dropped: AtomicU64,
    buffer: Mutex<Buffer>,
}

#[derive(Default)]
struct Buffer {
    endpoints: HashMap<EndpointId, usize>,
    relays: HashMap<RelayUrl, usize>,
    events: Vec<Event>,
}

#[derive(Serialize)]
struct Event {
    elapsed_us: u128,
    local: usize,
    peer: usize,
    operation: u64,
    #[serde(flatten)]
    stage: Stage,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Resolver {
    Dns,
    Pkarr,
}

#[derive(Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
enum Stage {
    LookupStarted { resolver: Resolver },
    LookupResult { relay_hints: Vec<usize> },
    LookupError,
    LookupCompleted,
    LookupTimedOut,
    LookupCancelled,
    DialStarted { relay_hints: Vec<usize> },
    DialTransportConnected { path: Path },
    DialTransportFailed { reason: &'static str },
    DialSetupFinished { phase: String, result: &'static str },
    DialCancelled,
    IncomingStarted { path: Path },
    IncomingTransportConnected { path: Path },
    IncomingTransportFailed { reason: &'static str },
    IncomingCancelled,
    RoomLinkAccepted { path: Path },
    RoomLinkPath { path: Path },
    RoomLinkLost,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Path {
    Direct,
    Relay { ordinal: usize },
    Other,
    Unknown,
}

fn ordinal<Key: Eq + std::hash::Hash + Clone>(
    ordinals: &mut HashMap<Key, usize>,
    key: &Key,
) -> usize {
    let next = ordinals.len() + 1;
    *ordinals.entry(key.clone()).or_insert(next)
}

impl Buffer {
    fn relay_hints(&mut self, address: &EndpointAddr) -> Vec<usize> {
        address
            .relay_urls()
            .map(|relay| ordinal(&mut self.relays, relay))
            .collect()
    }

    fn path(&mut self, address: Option<&TransportAddr>) -> Path {
        match address {
            Some(TransportAddr::Ip(_)) => Path::Direct,
            Some(TransportAddr::Relay(relay)) => Path::Relay {
                ordinal: ordinal(&mut self.relays, relay),
            },
            Some(_) => Path::Other,
            None => Path::Unknown,
        }
    }
}

impl Trace {
    fn new(started: Instant) -> Self {
        Self {
            started,
            active: AtomicBool::new(true),
            next_operation: AtomicU64::new(1),
            dropped: AtomicU64::new(0),
            buffer: Mutex::new(Buffer {
                events: Vec::with_capacity(MAX_EVENTS),
                ..Default::default()
            }),
        }
    }

    fn operation(&self, local: EndpointId, peer: EndpointId) -> Operation<'_> {
        Operation {
            trace: self,
            local,
            peer: Some(peer),
            ordinal: self.next_operation.fetch_add(1, Ordering::Relaxed),
        }
    }

    fn incoming_operation(&self, local: EndpointId) -> Operation<'_> {
        Operation {
            trace: self,
            local,
            peer: None,
            ordinal: self.next_operation.fetch_add(1, Ordering::Relaxed),
        }
    }

    fn serialize(&self) -> io::Result<Vec<u8>> {
        #[derive(Serialize)]
        struct Report<'a> {
            schema_version: u16,
            dropped_events: u64,
            events: &'a [Event],
        }

        let buffer = self
            .buffer
            .lock()
            .map_err(|_| io::Error::other("Reconnect trace lock poisoned"))?;
        Ok(serde_json::to_vec(&Report {
            schema_version: 2,
            dropped_events: self.dropped.load(Ordering::Relaxed),
            events: &buffer.events,
        })?)
    }
}

#[derive(Clone, Copy)]
struct Operation<'a> {
    trace: &'a Trace,
    local: EndpointId,
    peer: Option<EndpointId>,
    ordinal: u64,
}

impl Operation<'_> {
    fn record(self, stage: impl FnOnce(&mut Buffer) -> Stage) {
        if !self.trace.active.load(Ordering::Relaxed) {
            return;
        }
        let elapsed_us = self.trace.started.elapsed().as_micros();
        // Lookup and handshake lifecycle events are infrequent and never run
        // in an audio callback. Keep this short metadata section ordered so a
        // parallel resolver cannot silently lose its start or terminal event.
        if let Ok(mut buffer) = self.trace.buffer.lock()
            && buffer.events.len() < MAX_EVENTS
        {
            if !self.trace.active.load(Ordering::Relaxed) {
                return;
            }
            let local = ordinal(&mut buffer.endpoints, &self.local);
            // Until Iroh returns a ready connection, do not promote address
            // hints to a verified peer identity. Zero means unresolved here.
            let peer = self
                .peer
                .map_or(0, |peer| ordinal(&mut buffer.endpoints, &peer));
            let stage = stage(&mut buffer);
            buffer.events.push(Event {
                elapsed_us,
                local,
                peer,
                operation: self.ordinal,
                stage,
            });
            return;
        }
        self.trace.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) struct Recording(PathBuf);

pub(crate) fn start(paths: &DataPaths, started: Instant) -> io::Result<Option<Recording>> {
    if std::env::var("CAMPFIRE_TEST_ROOM_RECONNECT").as_deref() != Ok("1") {
        return Ok(None);
    }
    let directory = paths.settings.join("Diagnostics");
    std::fs::create_dir_all(&directory)?;
    TRACE
        .set(Trace::new(started))
        .map_err(|_| io::Error::other("Reconnect trace was already initialized"))?;
    Ok(Some(Recording(directory.join("room-reconnect.json"))))
}

impl Recording {
    pub(crate) fn finish(self) -> anyhow::Result<()> {
        let trace = TRACE.get().expect("Recording initializes the trace");
        trace.active.store(false, Ordering::Relaxed);
        crate::storage::write_atomically(&self.0, &trace.serialize()?)
    }
}

fn active() -> Option<&'static Trace> {
    TRACE
        .get()
        .filter(|trace| trace.active.load(Ordering::Relaxed))
}

pub(super) struct Lookup<'a> {
    operation: Operation<'a>,
    finished: bool,
}

impl Lookup<'static> {
    pub(super) fn start(local: EndpointId, peer: EndpointId, resolver: Resolver) -> Option<Self> {
        Some(Self::begin(active()?.operation(local, peer), resolver))
    }
}

impl<'a> Lookup<'a> {
    fn begin(operation: Operation<'a>, resolver: Resolver) -> Self {
        operation.record(|_| Stage::LookupStarted { resolver });
        Self {
            operation,
            finished: false,
        }
    }

    pub(super) fn result(&self, address: &EndpointAddr) {
        self.operation.record(|buffer| Stage::LookupResult {
            relay_hints: buffer.relay_hints(address),
        });
    }

    pub(super) fn error(&self) {
        self.operation.record(|_| Stage::LookupError);
    }

    pub(super) fn finish(mut self, timed_out: bool) {
        self.finished = true;
        self.operation.record(|_| {
            if timed_out {
                Stage::LookupTimedOut
            } else {
                Stage::LookupCompleted
            }
        });
    }
}

impl Drop for Lookup<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.operation.record(|_| Stage::LookupCancelled);
        }
    }
}

pub(super) struct Dial<'a> {
    operation: Operation<'a>,
    finished: bool,
}

impl Dial<'static> {
    pub(super) fn start(local: EndpointId, address: &EndpointAddr) -> Option<Self> {
        Some(Self::begin(active()?.operation(local, address.id), address))
    }
}

impl<'a> Dial<'a> {
    fn begin(operation: Operation<'a>, address: &EndpointAddr) -> Self {
        operation.record(|buffer| Stage::DialStarted {
            relay_hints: buffer.relay_hints(address),
        });
        Self {
            operation,
            finished: false,
        }
    }

    pub(super) fn transport_connected(&self, connection: &iroh::endpoint::Connection) {
        let selected = selected_address(connection);
        self.operation
            .record(|buffer| Stage::DialTransportConnected {
                path: buffer.path(selected.as_ref()),
            });
    }

    pub(super) fn transport_failed(&self, reason: &'static str) {
        self.operation
            .record(|_| Stage::DialTransportFailed { reason });
    }

    pub(super) fn finish(mut self, phase: String, result: &'static str) {
        self.finished = true;
        self.operation
            .record(|_| Stage::DialSetupFinished { phase, result });
    }
}

impl Drop for Dial<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.operation.record(|_| Stage::DialCancelled);
        }
    }
}

pub(super) struct IncomingHandshake<'a> {
    operation: Operation<'a>,
    finished: bool,
}

impl IncomingHandshake<'static> {
    pub(super) fn start(local: EndpointId, address: TransportAddr) -> Option<Self> {
        Some(Self::begin(active()?.incoming_operation(local), &address))
    }
}

impl<'a> IncomingHandshake<'a> {
    fn begin(operation: Operation<'a>, address: &TransportAddr) -> Self {
        operation.record(|buffer| Stage::IncomingStarted {
            path: buffer.path(Some(address)),
        });
        Self {
            operation,
            finished: false,
        }
    }

    pub(super) fn connected(mut self, connection: &iroh::endpoint::Connection) {
        self.finished = true;
        self.operation.peer = Some(connection.remote_id());
        let selected = selected_address(connection);
        self.operation
            .record(|buffer| Stage::IncomingTransportConnected {
                path: buffer.path(selected.as_ref()),
            });
    }

    pub(super) fn failed(mut self, reason: &'static str) {
        self.finished = true;
        self.operation
            .record(|_| Stage::IncomingTransportFailed { reason });
    }
}

impl Drop for IncomingHandshake<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.operation.record(|_| Stage::IncomingCancelled);
        }
    }
}

fn selected_address(connection: &iroh::endpoint::Connection) -> Option<TransportAddr> {
    let paths = connection.paths();
    paths
        .iter()
        .find(|path| path.is_selected())
        .map(|path| path.remote_addr().clone())
}

pub(super) fn record_room_link(local: EndpointId, connection: &iroh::endpoint::Connection) {
    record_connection(local, connection, |path| Stage::RoomLinkAccepted { path });
}

pub(super) fn sample_room_path(local: EndpointId, connection: &iroh::endpoint::Connection) {
    record_connection(local, connection, |path| Stage::RoomLinkPath { path });
}

pub(super) fn record_room_link_lost(local: EndpointId, peer: &str) {
    if let Some(trace) = active()
        && let Ok(peer) = peer.parse()
    {
        trace.operation(local, peer).record(|_| Stage::RoomLinkLost);
    }
}

fn record_connection(
    local: EndpointId,
    connection: &iroh::endpoint::Connection,
    stage: impl FnOnce(Path) -> Stage,
) {
    if let Some(trace) = active() {
        // Take the library snapshot before entering our metadata lock.
        let selected = selected_address(connection);
        trace
            .operation(local, connection.remote_id())
            .record(|buffer| stage(buffer.path(selected.as_ref())));
    }
}

mod tests;
