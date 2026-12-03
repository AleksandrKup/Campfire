use super::{Gateway, IO_TIMEOUT, MappingReason, Provider, RequestFailure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    net::{IpAddr, SocketAddrV4},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize)]
struct PendingAllocation {
    gateway: IpAddr,
    local: SocketAddrV4,
    expires_millis: u64,
    #[serde(default)]
    issued_millis: u64,
    #[serde(default)]
    external_port: Option<std::num::NonZeroU16>,
    #[serde(default)]
    confirmed_expires_millis: Option<u64>,
    #[serde(default)]
    service: String,
}

pub(super) fn service_identity(gateway: &Gateway<impl Provider>) -> String {
    let mut digest = Sha256::new();
    for part in [
        gateway.addr.to_string(),
        gateway.service_type.clone(),
        gateway.control_url.clone(),
    ] {
        digest.update(part.as_bytes());
        digest.update([0]);
    }
    format!("{:x}", digest.finalize())
}

fn path(remembered: &Path) -> PathBuf {
    remembered.with_file_name("room-upnp-pending.json")
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

pub(super) fn save(
    remembered: &Path,
    gateway: &Gateway<impl Provider>,
    local: SocketAddrV4,
    lease: Duration,
    external_port: Option<std::num::NonZeroU16>,
    confirmed_remaining: Option<Duration>,
) -> Result<(), MappingReason> {
    let issued_millis = now_millis();
    let pending = PendingAllocation {
        gateway: gateway.addr.ip(),
        local,
        expires_millis: issued_millis.saturating_add((lease + IO_TIMEOUT).as_millis() as u64),
        issued_millis,
        external_port,
        confirmed_expires_millis: confirmed_remaining
            .map(|remaining| issued_millis.saturating_add(remaining.as_millis() as u64)),
        service: service_identity(gateway),
    };
    serde_json::to_vec(&pending)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| crate::storage::write_atomically(&path(remembered), &bytes))
        .map_err(|_| MappingReason::PortRequest(RequestFailure::RequestFailed))
}

pub(super) struct SavedLease {
    pub(super) remaining: Duration,
    pub(super) candidate: Option<std::num::NonZeroU16>,
    pub(super) confirmed_remaining: Option<Duration>,
}

pub(super) fn confirm(
    remembered: &Path,
    gateway: &Gateway<impl Provider>,
    local: SocketAddrV4,
    external_port: std::num::NonZeroU16,
    remaining: Duration,
    possible_remaining: Duration,
) {
    let issued_millis = now_millis();
    let pending = PendingAllocation {
        gateway: gateway.addr.ip(),
        local,
        issued_millis,
        external_port: Some(external_port),
        expires_millis: issued_millis.saturating_add(possible_remaining.as_millis() as u64),
        confirmed_expires_millis: Some(issued_millis.saturating_add(remaining.as_millis() as u64)),
        service: service_identity(gateway),
    };
    if let Ok(bytes) = serde_json::to_vec(&pending) {
        let _ = crate::storage::write_atomically(&path(remembered), &bytes);
    }
}

pub(super) fn remaining(
    remembered: &Path,
    lease: Duration,
    gateway: &Gateway<impl Provider>,
    local: SocketAddrV4,
) -> Option<SavedLease> {
    let uncertain = || SavedLease {
        remaining: lease + IO_TIMEOUT,
        candidate: None,
        confirmed_remaining: None,
    };
    let pending_path = path(remembered);
    let file = match std::fs::File::open(&pending_path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        // An unreadable marker may still represent an active mapping. Wait
        // once for a bounded lease; never interpret corruption as permission
        // to allocate another port immediately.
        Err(_) => return Some(uncertain()),
    };
    let mut bytes = Vec::new();
    let parsed = file
        .take(1025)
        .read_to_end(&mut bytes)
        .ok()
        .filter(|_| bytes.len() <= 1024)
        .and_then(|_| serde_json::from_slice::<PendingAllocation>(&bytes).ok())
        .filter(|pending| {
            pending.local.port() != 0
                && !pending.local.ip().is_unspecified()
                && !pending.gateway.is_unspecified()
        });
    let Some(pending) = parsed else {
        return Some(uncertain());
    };
    let now = now_millis();
    if pending.issued_millis == 0
        || pending.issued_millis > now
        || pending.expires_millis < pending.issued_millis
    {
        return Some(uncertain());
    }
    let remaining = pending.expires_millis.saturating_sub(now);
    if remaining == 0 {
        clear(remembered);
        None
    } else {
        // A backward wall-clock adjustment or damaged timestamp cannot cause
        // an unbounded wait. Runtime deadlines use monotonic Instant.
        let same_route = pending.gateway == gateway.addr.ip()
            && pending.service == service_identity(gateway)
            && pending.local == local
            && Duration::from_millis(remaining) <= lease + IO_TIMEOUT;
        Some(SavedLease {
            remaining: Duration::from_millis(remaining).min(lease + IO_TIMEOUT),
            candidate: pending.external_port.filter(|_| same_route),
            confirmed_remaining: pending
                .confirmed_expires_millis
                .filter(|expires| {
                    same_route
                        && pending.external_port.is_some()
                        && *expires > now
                        && *expires <= pending.expires_millis
                        && Duration::from_millis(*expires - now) <= lease
                })
                .map(|expires| Duration::from_millis(expires - now)),
        })
    }
}

pub(super) fn clear(remembered: &Path) {
    let _ = std::fs::remove_file(path(remembered));
}
