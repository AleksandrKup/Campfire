use anyhow::{Context, Result, ensure};
use campfire_application::room::notice::Notice;
use iroh::{EndpointAddr, PublicKey, TransportAddr, endpoint::Connection};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const CACHE_LIFETIME_SECONDS: u64 = 7 * 86_400;
const MAX_CACHED_ROUTES: usize = 512;
const MAX_DISCOVERED_ROUTES: usize = 4096;
const MAX_CACHE_BYTES: u64 = 512 * 1024;
const MAX_ADDRESS_HINTS: usize = 8;
// Allow the preferred direction to finish its 15-second QUIC transport
// attempt before initiating the reverse direction.
const REVERSE_DIAL_GRACE: Duration = Duration::from_secs(16);
// Older profiles and peers can contain a longer list. Accept it while
// limiting how many addresses are handed to a new connection attempt.
const MAX_ACCEPTED_HINTS: usize = 32;

#[derive(Clone, Serialize, Deserialize)]
struct ConfirmedRoute {
    address: EndpointAddr,
    confirmed_at: u64,
}
/// Authenticated direct addresses are hints only. Reuse the local cache's
/// validation, limits and newest-route choice when moving a session.
#[derive(Serialize, Deserialize)]
pub(super) struct RouteSnapshot(Vec<ConfirmedRoute>);

impl RouteSnapshot {
    pub(super) fn collect(
        settings: &Path,
        room_id: String,
        owner: PublicKey,
        connected: &[super::Member],
    ) -> Result<Self> {
        let mut directory = PeerDirectory::load(
            settings,
            room_id,
            owner,
            ReturningRoutes {
                admitted_by_creator: true,
                ..Default::default()
            },
        )?;
        // The room actor batches writes. A transfer can start before its first
        // flush or right after a peer changed devices. Take current, authenticated
        // peers as primary hints, then keep any observed return path that fits.
        let now = super::timestamp();
        for peer in connected {
            let mut address = peer.address.clone();
            if !valid_address(&address) || address.id == owner {
                continue;
            }
            if let Some(previous) = directory.confirmed.get(&address.id) {
                for hint in &previous.address.addrs {
                    if address.addrs.len() >= MAX_ADDRESS_HINTS {
                        break;
                    }
                    address.addrs.insert(hint.clone());
                }
            }
            directory.remember_at(address, now);
        }
        Ok(Self(directory.confirmed.into_values().collect()))
    }

    pub(super) fn validate(&self, owner: PublicKey) -> Result<()> {
        ensure!(
            self.0.len() <= MAX_CACHED_ROUTES
                && self.0.iter().all(|route| {
                    route.address.id != owner
                        && valid_address(&route.address)
                        && route.confirmed_at <= super::timestamp().saturating_add(300)
                }),
            "Invalid direct route snapshot"
        );
        Ok(())
    }

    pub(super) fn merge(&self, settings: &Path, room_id: String, owner: PublicKey) -> Result<()> {
        self.validate(owner)?;
        let mut directory = PeerDirectory::load(
            settings,
            room_id,
            owner,
            ReturningRoutes {
                admitted_by_creator: true,
                ..Default::default()
            },
        )?;
        for route in &self.0 {
            if directory
                .confirmed
                .get(&route.address.id)
                .is_none_or(|old| {
                    old.confirmed_at < route.confirmed_at
                        || (old.confirmed_at == route.confirmed_at && old.address != route.address)
                })
            {
                directory.confirmed.insert(route.address.id, route.clone());
                directory.dirty = true;
            }
        }
        directory.trim(super::timestamp());
        directory.flush()
    }
}
#[derive(Serialize, Deserialize)]
struct SavedDirectory {
    schema_version: u32,
    room_id: String,
    routes: Vec<ConfirmedRoute>,
}
struct Attempt {
    last: Instant,
    count: u8,
}

#[derive(Default)]
pub(super) struct ReturningRoutes {
    pub(super) members: BTreeSet<PublicKey>,
    pub(super) admitted_by_creator: bool,
}

impl ReturningRoutes {
    fn keep(&self, route: &ConfirmedRoute, now: u64) -> bool {
        self.admitted_by_creator
            || self.members.contains(&route.address.id)
            || route.confirmed_at.saturating_add(CACHE_LIFETIME_SECONDS) > now
    }
}

#[derive(Clone, Copy)]
pub(super) enum DialRoutes {
    ConfirmedWithFreshHints,
    Known,
    KnownWithReverseFallback,
}

/// Addresses are hints, never admission credentials. Only successfully
/// authenticated connections are persisted; rosters are bounded RAM hints.
pub(super) struct PeerDirectory {
    path: PathBuf,
    room_id: String,
    own_id: PublicKey,
    confirmed: BTreeMap<PublicKey, ConfirmedRoute>,
    returning: ReturningRoutes,
    contact_paths: BTreeMap<PublicKey, std::net::SocketAddr>,
    advertised: BTreeMap<PublicKey, EndpointAddr>,
    attempts: BTreeMap<PublicKey, Attempt>,
    reverse_dial_waits: BTreeMap<PublicKey, Instant>,
    dirty: bool,
    read_only: bool,
}

impl PeerDirectory {
    pub(super) fn load(
        settings: &Path,
        room_id: String,
        own_id: PublicKey,
        returning: ReturningRoutes,
    ) -> Result<Self> {
        ensure!(
            room_id.len() == 64
                && room_id
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "Invalid room cache identifier"
        );
        let path = settings.join("RoomPeers").join(format!("{room_id}.json"));
        let mut directory = Self {
            path,
            room_id,
            own_id,
            confirmed: BTreeMap::new(),
            returning,
            contact_paths: BTreeMap::new(),
            advertised: BTreeMap::new(),
            attempts: BTreeMap::new(),
            reverse_dial_waits: BTreeMap::new(),
            dirty: false,
            read_only: false,
        };
        match directory.read() {
            Ok(Some(saved)) => {
                let now = super::timestamp();
                for route in saved.routes {
                    if route.address.id != own_id
                        && valid_address(&route.address)
                        && route.confirmed_at <= now.saturating_add(300)
                        && directory.returning.keep(&route, now)
                    {
                        directory.confirmed.insert(route.address.id, route);
                    }
                }
            }
            Ok(None) => {}
            Err(_) => directory.read_only = true,
        }
        Ok(directory)
    }

    fn read(&self) -> Result<Option<SavedDirectory>> {
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_CACHE_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_CACHE_BYTES,
            "Room discovery cache is too large"
        );
        let saved: SavedDirectory = serde_json::from_slice(&bytes)?;
        ensure!(
            saved.schema_version == 1
                && saved.room_id == self.room_id
                && saved.routes.len() <= MAX_CACHED_ROUTES,
            "Unsupported room discovery cache"
        );
        Ok(Some(saved))
    }

    pub(super) fn notice(&self) -> Option<Notice> {
        self.read_only.then_some(Notice::RouteCacheUnreadable)
    }

    pub(super) fn retry_after_network_change(&mut self) {
        // Backoff belongs to the previous network conditions. Routes remain
        // hints and must still pass the normal admission checks on reconnect.
        self.attempts.clear();
        self.reverse_dial_waits.clear();
    }

    pub(super) fn retry_after_admission_change(&mut self) {
        // A fresh permit can unblock a failed handshake without changing the
        // network. Do not postpone the reverse direction's existing grace period.
        self.attempts.clear();
    }

    pub(super) fn update_returning_routes(&mut self, returning: ReturningRoutes) {
        self.returning = returning;
    }

    fn remember_authenticated(&mut self, address: EndpointAddr) {
        self.remember_at(address, super::timestamp());
    }

    pub(super) fn remember_connection(
        &mut self,
        advertised: &EndpointAddr,
        connection: &Connection,
    ) {
        if advertised.id != connection.remote_id() {
            return;
        }
        let direct_socket = crate::shared_endpoint::selected_direct_path(connection);
        let address = direct_socket.map_or_else(
            || advertised.clone(),
            |socket| with_observed_direct_path(advertised, socket),
        );
        self.remember_authenticated(address);
    }
    fn remember_at(&mut self, address: EndpointAddr, now: u64) {
        if address.id == self.own_id || !valid_address(&address) {
            return;
        }
        self.attempts.remove(&address.id);
        self.reverse_dial_waits.remove(&address.id);
        self.advertised.remove(&address.id);
        if self.confirmed.get(&address.id).is_some_and(|route| {
            route.address == address && now.saturating_sub(route.confirmed_at) < 3600
        }) {
            return;
        }
        self.confirmed.insert(
            address.id,
            ConfirmedRoute {
                address,
                confirmed_at: now,
            },
        );
        self.trim(now);
        self.dirty = true;
    }

    pub(super) fn observe_contacts(&mut self, paths: &crate::shared_endpoint::ContactPaths) {
        // A friend is not a room member. Only refresh a route for an identity
        // already admitted here or previously authenticated in this room.
        let mut current = BTreeMap::new();
        for (&key, &path) in paths {
            if let Some(socket) = path
                && key != self.own_id
                && (self.returning.members.contains(&key) || self.confirmed.contains_key(&key))
            {
                if self.contact_paths.get(&key) != Some(&socket)
                    && let Some(attempt) = self.attempts.get_mut(&key)
                {
                    attempt.count = 1;
                }
                current.insert(key, socket);
            }
        }
        self.contact_paths = current;
    }

    pub(super) fn observe_invitation(&mut self, invite: &super::Invite) {
        if invite.validity.automatic_admission {
            self.observe_roster(
                invite
                    .admission_seed
                    .iter()
                    .chain(&invite.participant_routes)
                    .cloned(),
            );
        }
    }

    pub(super) fn observe_roster(&mut self, addresses: impl IntoIterator<Item = EndpointAddr>) {
        for address in addresses {
            if address.id != self.own_id
                && valid_address(&address)
                && (self.advertised.contains_key(&address.id)
                    || self.advertised.len() < MAX_DISCOVERED_ROUTES)
            {
                // A genuinely new candidate can unblock an old failed route.
                // Keep the last attempt time so repeated rosters cannot bypass
                // the minimum retry interval.
                let previous = self
                    .advertised
                    .get(&address.id)
                    .or_else(|| self.confirmed.get(&address.id).map(|route| &route.address));
                if previous.is_none_or(|previous| !address.addrs.is_subset(&previous.addrs))
                    && let Some(attempt) = self.attempts.get_mut(&address.id)
                {
                    attempt.count = 1;
                }
                self.advertised.insert(address.id, address);
            }
        }
    }

    pub(super) fn connection_route(&self, fallback: &EndpointAddr) -> EndpointAddr {
        // The creator is dialled separately from the other mesh peers, but its
        // saved invitation must not hide newer routes learned from a peer.
        // These are only dial hints: the normal QUIC identity and room admission
        // checks still authenticate the endpoint before it can join the room.
        let mut address = EndpointAddr::new(fallback.id);
        if let Some(socket) = self.contact_paths.get(&fallback.id) {
            address.addrs.insert(TransportAddr::Ip(*socket));
        }
        for candidate in self
            .advertised
            .get(&fallback.id)
            .into_iter()
            .chain(std::iter::once(fallback))
            .chain(self.confirmed.get(&fallback.id).map(|route| &route.address))
        {
            for route in &candidate.addrs {
                if address.addrs.len() >= MAX_ADDRESS_HINTS {
                    return address;
                }
                address.addrs.insert(route.clone());
            }
        }
        address
    }

    pub(super) fn pending(
        &mut self,
        source: DialRoutes,
        eligible: impl Fn(&PublicKey) -> bool,
        slots: usize,
    ) -> Vec<EndpointAddr> {
        self.pending_at(source, eligible, slots, Instant::now())
    }
    fn pending_at(
        &mut self,
        source: DialRoutes,
        eligible: impl Fn(&PublicKey) -> bool,
        slots: usize,
        now: Instant,
    ) -> Vec<EndpointAddr> {
        self.trim(super::timestamp());
        let mut routes: BTreeMap<_, _> = self
            .confirmed
            .iter()
            .map(|(key, route)| (*key, route.address.clone()))
            .collect();
        let known_only = matches!(source, DialRoutes::ConfirmedWithFreshHints);
        for (key, address) in &self.advertised {
            if known_only && !routes.contains_key(key) && !self.returning.members.contains(key) {
                continue;
            }
            let mut combined = address.clone();
            if let Some(confirmed) = routes.remove(key) {
                for route in confirmed.addrs {
                    if combined.addrs.len() >= MAX_ADDRESS_HINTS {
                        break;
                    }
                    combined.addrs.insert(route);
                }
            }
            routes.insert(*key, combined);
        }
        for (&key, &socket) in &self.contact_paths {
            if self.returning.members.contains(&key) || self.confirmed.contains_key(&key) {
                let route = routes.entry(key).or_insert_with(|| EndpointAddr::new(key));
                *route = with_observed_direct_path(route, socket);
            }
        }
        let prefer_higher_key = matches!(source, DialRoutes::KnownWithReverseFallback);
        let own_id = self.own_id;
        let mut candidates: Vec<_> = routes
            .into_iter()
            .filter(|(key, _)| eligible(key))
            .filter(|(key, _)| {
                if !prefer_higher_key || own_id > *key {
                    return true;
                }
                let waiting_since = self.reverse_dial_waits.entry(*key).or_insert(now);
                now.saturating_duration_since(*waiting_since) >= REVERSE_DIAL_GRACE
            })
            .filter(|(key, _)| {
                self.attempts.get(key).is_none_or(|attempt| {
                    now.saturating_duration_since(attempt.last)
                        >= Duration::from_secs(4u64 << attempt.count.saturating_sub(1).min(4))
                })
            })
            .collect();
        candidates.sort_by_key(|(key, _)| {
            (
                !self.contact_paths.contains_key(key) && !self.advertised.contains_key(key),
                self.attempts.get(key).map(|attempt| attempt.last),
            )
        });
        candidates
            .into_iter()
            .take(slots)
            .map(|(key, mut address)| {
                let count = self
                    .attempts
                    .get(&key)
                    .map_or(1, |attempt| attempt.count.saturating_add(1));
                self.attempts.insert(key, Attempt { last: now, count });
                if address.addrs.len() > MAX_ADDRESS_HINTS {
                    address.addrs = address.addrs.into_iter().take(MAX_ADDRESS_HINTS).collect();
                }
                address
            })
            .collect()
    }

    fn trim(&mut self, now: u64) {
        let before = self.confirmed.len();
        self.confirmed
            .retain(|_, route| self.returning.keep(route, now));
        while self.confirmed.len() > MAX_CACHED_ROUTES {
            let oldest = self
                .confirmed
                .iter()
                .min_by_key(|(_, route)| route.confirmed_at)
                .map(|(key, _)| *key)
                .unwrap();
            self.confirmed.remove(&oldest);
        }
        self.dirty |= before != self.confirmed.len();
        let has_route = |key: &PublicKey| {
            self.confirmed.contains_key(key)
                || self.advertised.contains_key(key)
                || self.contact_paths.contains_key(key)
        };
        self.attempts.retain(|key, _| has_route(key));
        self.reverse_dial_waits.retain(|key, _| has_route(key));
    }

    pub(super) fn flush(&mut self) -> Result<()> {
        if !self.dirty || self.read_only {
            return Ok(());
        }
        let mut routes: Vec<_> = self.confirmed.values().collect();
        routes.sort_by_key(|route| std::cmp::Reverse(route.confirmed_at));
        let mut budget = MAX_CACHE_BYTES as usize - 4096;
        let routes = routes
            .into_iter()
            .filter_map(|route| {
                let size = serde_json::to_vec(route).ok()?.len() + 1;
                if size > budget {
                    return None;
                }
                budget -= size;
                Some(route.clone())
            })
            .collect();
        let saved = SavedDirectory {
            schema_version: 1,
            room_id: self.room_id.clone(),
            routes,
        };
        let bytes = serde_json::to_vec(&saved)?;
        ensure!(
            bytes.len() as u64 <= MAX_CACHE_BYTES,
            "Room discovery cache is too large"
        );
        std::fs::create_dir_all(self.path.parent().context("Missing room cache directory")?)?;
        crate::storage::write_atomically(&self.path, &bytes)?;
        self.dirty = false;
        Ok(())
    }
}

pub(super) fn valid_address(address: &EndpointAddr) -> bool {
    !address.addrs.is_empty()
        && address.addrs.len() <= MAX_ACCEPTED_HINTS
        && address
            .addrs
            .iter()
            .all(|route| matches!(route, TransportAddr::Ip(_)))
        && serde_json::to_vec(address).is_ok_and(|bytes| bytes.len() <= 4096)
}

fn with_observed_direct_path(
    advertised: &EndpointAddr,
    socket: std::net::SocketAddr,
) -> EndpointAddr {
    // Keep the proven return path local to this directory. Roster and hello
    // packets continue to carry the addresses the peer chose to advertise.
    if !valid_address(advertised) {
        return EndpointAddr::new(advertised.id).with_ip_addr(socket);
    }
    let mut address = EndpointAddr::new(advertised.id).with_ip_addr(socket);
    for hint in &advertised.addrs {
        if address.addrs.len() == MAX_ADDRESS_HINTS {
            break;
        }
        address.addrs.insert(hint.clone());
    }
    address
}

#[cfg(feature = "test-support")]
pub(crate) mod tests;
