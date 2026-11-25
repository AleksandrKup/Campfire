use super::{contacts, room};
use anyhow::{Context, Result};
use iroh::{
    Endpoint,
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
    binding: watch::Receiver<Option<Binding>>,
    room: RoomIncoming,
}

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
    pub(super) endpoint: Endpoint,
    pub(super) mapping: watch::Receiver<Option<room::PortMappingStatus>>,
}

impl SharedEndpoint {
    pub(super) fn new() -> (Self, watch::Sender<Option<Binding>>) {
        let (publisher, binding) = watch::channel(None);
        (
            Self {
                binding,
                room: Default::default(),
            },
            publisher,
        )
    }

    pub(crate) fn network_status(&self) -> (Option<SocketAddrV4>, Option<room::PortMappingStatus>) {
        let binding = self.binding.borrow();
        let Some(binding) = binding.as_ref() else {
            return (None, None);
        };
        let status = binding.mapping.borrow().clone();
        let local = match &status {
            Some(room::PortMappingStatus::Active { local, .. }) => Some(*local),
            _ => local_ipv4(&binding.endpoint),
        };
        (local, status)
    }

    pub(super) async fn open_room(
        &mut self,
        shutdown: &mut watch::Receiver<bool>,
    ) -> Result<Option<(Binding, mpsc::Receiver<Accepting>)>> {
        let binding = tokio::select! {
            biased;
            _ = shutdown.wait_for(|stopped| *stopped) => return Ok(None),
            ready = self.binding.wait_for(Option::is_some) => {
                ready.context("Общий UDP-порт Campfire недоступен")?
                    .clone().context("Общий UDP-порт Campfire недоступен")?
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

    pub(super) fn route_incoming(&self, endpoint: Endpoint) -> mpsc::Receiver<Accepting> {
        let room = self.room.clone();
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
