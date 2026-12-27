use super::{contacts, room};
use anyhow::{Context, Result};
use campfire_application::network_settings::{
    LocalEndpoint,
    binding::{BindingReason, ProfileBindingFailure, ServiceKind},
};
use iroh::{
    Endpoint, EndpointId, TransportAddr,
    endpoint::{Accepting, ConnectingError, Connection, Incoming},
};
use std::{
    net::{SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Semaphore, mpsc, watch};

const INCOMING_CAPACITY: usize = 64;

#[derive(Clone)]
pub(crate) struct SharedEndpoint {
    binding: watch::Receiver<Option<Result<Binding, ProfileBindingFailure>>>,
    room: RoomIncoming,
    handoff: RoomIncoming,
}

pub(super) type BindingPublisher = watch::Sender<Option<Result<Binding, ProfileBindingFailure>>>;

type RoomIncoming = Arc<Mutex<Option<mpsc::Sender<Accepting>>>>;

pub(super) enum IncomingConnection {
    Dedicated(Box<Incoming>),
    Shared(Accepting),
}

impl IncomingConnection {
    pub(super) async fn next(
        endpoint: &Endpoint,
        incoming: &mut Option<mpsc::Receiver<Accepting>>,
    ) -> Option<Self> {
        if let Some(incoming) = incoming {
            incoming.recv().await.map(Self::Shared)
        } else {
            endpoint
                .accept()
                .await
                .map(|incoming| Self::Dedicated(Box::new(incoming)))
        }
    }

    pub(super) async fn finish(self) -> Result<Connection, ConnectingError> {
        match self {
            Self::Dedicated(incoming) => (*incoming).await,
            Self::Shared(incoming) => incoming.await,
        }
    }

    pub(super) fn refuse(self) {
        if let Self::Dedicated(incoming) = self {
            incoming.refuse();
        }
        // Dropping the shared Accepting future cancels its handshake.
    }
}

#[derive(Clone)]
pub(super) struct Binding {
    pub(super) runtime: tokio::runtime::Handle,
    pub(super) loopback: bool,
    pub(super) endpoint: Endpoint,
    pub(super) mapping: watch::Receiver<Option<room::PortMappingStatus>>,
    pub(super) contact_paths: watch::Receiver<ContactPaths>,
}

// Shared contacts and rooms use the same QUIC identity and UDP socket.
// Only paths from a completed, authenticated contact exchange belong here.
pub(super) type ContactPaths = std::collections::BTreeMap<EndpointId, Option<SocketAddr>>;

pub(super) fn selected_direct_path(connection: &Connection) -> Option<SocketAddr> {
    connection
        .paths()
        .into_iter()
        .find(|path| path.is_selected())
        .and_then(|path| match path.remote_addr() {
            TransportAddr::Ip(socket) => Some(*socket),
            _ => None,
        })
}

impl SharedEndpoint {
    pub(super) fn network_status(&self) -> (LocalEndpoint, Option<room::PortMappingStatus>) {
        match &*self.binding.borrow() {
            Some(Ok(binding)) => (
                local_ipv4(&binding.endpoint)
                    .map_or(LocalEndpoint::Unpublished, LocalEndpoint::Bound),
                binding.mapping.borrow().clone(),
            ),
            Some(Err(reason)) => (LocalEndpoint::Failed(reason.clone()), None),
            None => (LocalEndpoint::Unpublished, None),
        }
    }

    pub(super) fn new() -> (Self, BindingPublisher) {
        let (publisher, binding) = watch::channel(None);
        (
            Self {
                binding,
                room: Default::default(),
                handoff: Default::default(),
            },
            publisher,
        )
    }

    pub(super) async fn open_room(
        &mut self,
        shutdown: &mut watch::Receiver<bool>,
    ) -> Result<Option<(Binding, mpsc::Receiver<Accepting>)>> {
        let unavailable = || ProfileBindingFailure {
            service: ServiceKind::Room,
            reason: BindingReason::SharedPortUnavailable,
        };
        let binding = tokio::select! {
            biased;
            _ = shutdown.wait_for(|stopped| *stopped) => return Ok(None),
            ready = self.binding.wait_for(Option::is_some) => {
                let published = ready.with_context(unavailable)?;
                let outcome = published.as_ref().ok_or_else(unavailable)?;
                outcome.clone()?
            }
        };
        let (incoming, receiver) = mpsc::channel(INCOMING_CAPACITY);
        let mut active = self.room.lock().unwrap_or_else(|error| error.into_inner());
        if *shutdown.borrow() || shutdown.has_changed().is_err() {
            return Ok(None);
        }
        *active = Some(incoming);
        Ok(Some((binding, receiver)))
    }

    pub(super) fn binding_in_progress(&self) -> bool {
        // A failed bind or a closed publisher cannot become ready by waiting.
        self.binding.borrow().is_none() && self.binding.has_changed().is_ok()
    }

    pub(super) fn handoff_binding(&self) -> Option<Binding> {
        self.binding.borrow().as_ref()?.as_ref().ok().cloned()
    }

    pub(super) fn accept_handoff(&self) -> Option<mpsc::Receiver<Accepting>> {
        let mut active = self
            .handoff
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if active.as_ref().is_some_and(|sender| !sender.is_closed()) {
            return None;
        }
        let (sender, receiver) = mpsc::channel(2);
        *active = Some(sender);
        Some(receiver)
    }

    pub(super) fn route_incoming(&self, endpoint: Endpoint) -> mpsc::Receiver<Accepting> {
        let room = self.room.clone();
        let handoff = self.handoff.clone();
        let (contacts, receiver) = mpsc::channel(INCOMING_CAPACITY);
        tokio::spawn(async move {
            let available = Arc::new(Semaphore::new(INCOMING_CAPACITY));
            while let Some(incoming) = endpoint.accept().await {
                let Ok(permit) = available.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                // Capture the current room before starting the handshake.
                let room = room
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone();
                let contacts = contacts.clone();
                let handoff = handoff
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let Ok(mut accepting) = incoming.accept() else {
                        return;
                    };
                    let Ok(Ok(protocol)) =
                        tokio::time::timeout(Duration::from_secs(4), accepting.alpn()).await
                    else {
                        return;
                    };
                    let target = match protocol.as_slice() {
                        contacts::SHARED_ALPN => Some(contacts),
                        room::ALPN => room,
                        super::handoff::ALPN => handoff,
                        _ => None,
                    };
                    if let Some(target) = target {
                        let _ = target.try_send(accepting);
                    }
                });
            }
        });
        receiver
    }
}

pub(super) fn local_ipv4(endpoint: &Endpoint) -> Option<SocketAddrV4> {
    let mut socket = endpoint
        .bound_sockets()
        .into_iter()
        .find_map(|socket| match socket {
            SocketAddr::V4(socket) => Some(socket),
            SocketAddr::V6(_) => None,
        })?;
    if socket.ip().is_unspecified()
        && let Some(ip) = endpoint
            .addr()
            .ip_addrs()
            .find_map(|address| match address {
                SocketAddr::V4(candidate)
                    if candidate.port() == socket.port()
                        && !candidate.ip().is_loopback()
                        && !candidate.ip().is_unspecified() =>
                {
                    Some(*candidate.ip())
                }
                _ => None,
            })
    {
        socket.set_ip(ip);
    }
    Some(socket)
}

#[test]
fn endpoint_initialization_stops_waiting_if_the_publisher_is_gone() {
    let (endpoint, publisher) = SharedEndpoint::new();
    assert!(endpoint.binding_in_progress());
    drop(publisher);
    assert!(!endpoint.binding_in_progress());
    assert!(endpoint.handoff_binding().is_none());
}
