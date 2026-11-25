pub(super) mod handshakes;
use iroh::Endpoint;

pub struct FixtureSnapshot {
    pub(super) runtime_id: tokio::runtime::Id,
    pub(super) incoming: u64,
    pub(super) last_incoming: Option<IncomingSample>,
    pub(super) phase: String,
    pub(super) socket: SocketActivity,
    pub(super) bound_sockets: Vec<std::net::SocketAddr>,
}

#[derive(Clone, Copy, Debug)]
pub struct SocketActivity {
    pub(super) sent_v4: u64,
    pub(super) sent_v6: u64,
    pub(super) received_v4: u64,
    pub(super) received_v6: u64,
    link_changes: u64,
}

impl SocketActivity {
    pub(super) fn read(endpoint: &Endpoint) -> Self {
        let socket = &endpoint.metrics().socket;
        Self {
            sent_v4: socket.send_ipv4.get(),
            sent_v6: socket.send_ipv6.get(),
            received_v4: socket.recv_data_ipv4.get(),
            received_v6: socket.recv_data_ipv6.get(),
            link_changes: socket.actor_link_change.get(),
        }
    }

    pub(super) fn since(self, start: Self) -> Self {
        Self {
            sent_v4: self.sent_v4.saturating_sub(start.sent_v4),
            sent_v6: self.sent_v6.saturating_sub(start.sent_v6),
            received_v4: self.received_v4.saturating_sub(start.received_v4),
            received_v6: self.received_v6.saturating_sub(start.received_v6),
            link_changes: self.link_changes.saturating_sub(start.link_changes),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct IncomingSample {
    pub(super) peer: Option<std::net::SocketAddr>,
    pub(super) local: Option<std::net::IpAddr>,
    phase: std::sync::Arc<std::sync::atomic::AtomicU8>,
}
impl IncomingSample {
    pub(super) fn new(incoming: &iroh::endpoint::Incoming) -> Self {
        let peer = match incoming.remote_addr() {
            iroh::endpoint::IncomingAddr::Ip(address) => Some(address),
            _ => None,
        };
        let local = match incoming.local_addr() {
            iroh::endpoint::LocalTransportAddr::Ip(ip) => ip,
            _ => None,
        };
        Self {
            peer,
            local,
            phase: Default::default(),
        }
    }
    pub(super) fn handshake(&self, completed: bool) {
        self.phase.store(
            if completed { 1 } else { 2 },
            std::sync::atomic::Ordering::Release,
        );
    }
    pub(super) fn phase(&self) -> &'static str {
        match self.phase.load(std::sync::atomic::Ordering::Acquire) {
            0 => "handshake-pending",
            1 => "handshake-complete",
            _ => "handshake-error",
        }
    }
}
