use super::{
    Gateway, IO_TIMEOUT, LEASE_SECONDS, MappingReason, NonZeroU16, PortMappingStatus, Provider,
    RememberedPort, RequestFailure, Tokio, UDP, allocate_any_port, discover_router, external_ip,
    owns_udp_mapping, release_port, request_port, router_route,
};
use campfire_application::network_settings::upnp::MappingFailure;
use iroh::Endpoint;
use std::{
    future::Future,
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
    sync::{Arc, mpsc::Sender},
    time::Duration,
};
use tokio::{
    sync::{Notify, oneshot},
    time::{self, Instant},
};

pub(super) struct Timing {
    lease: Duration,
    renewal: Duration,
    retry: Duration,
    retry_max: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            lease: Duration::from_secs(u64::from(LEASE_SECONDS)),
            renewal: Duration::from_secs(u64::from(LEASE_SECONDS / 3)),
            retry: Duration::from_secs(3),
            retry_max: Duration::from_secs(30),
        }
    }
}

pub(super) struct Worker {
    pub(super) endpoint: Endpoint,
    pub(super) port: u16,
    pub(super) remembered_path: PathBuf,
    pub(super) status: Sender<PortMappingStatus>,
    pub(super) stopping: oneshot::Receiver<()>,
    pub(super) network_changed: Arc<Notify>,
    pub(super) timing: Timing,
}

pub(super) trait Discovery: Send {
    type Router: Provider + Clone + Send + Sync;

    fn route(&self) -> Result<(Ipv4Addr, Ipv4Addr), MappingReason>;
    fn gateway(
        &mut self,
        route: (Ipv4Addr, Ipv4Addr),
    ) -> impl Future<Output = Result<Gateway<Self::Router>, MappingReason>> + Send;
}

pub(super) struct SystemDiscovery;

impl Discovery for SystemDiscovery {
    type Router = Tokio;

    fn route(&self) -> Result<(Ipv4Addr, Ipv4Addr), MappingReason> {
        router_route()
    }

    async fn gateway(
        &mut self,
        route: (Ipv4Addr, Ipv4Addr),
    ) -> Result<Gateway<Tokio>, MappingReason> {
        discover_router(route.0, route.1)
            .await
            .map(|(gateway, _)| gateway)
    }
}

struct Lease<Router: Provider> {
    gateway: Gateway<Router>,
    local: SocketAddrV4,
    candidate: NonZeroU16,
    // Conservative lower bound for a confirmed lease and upper bound for a
    // request whose reply may have been lost. Only the former is advertised.
    confirmed_until: Option<Instant>,
    possible_until: Option<Instant>,
    unknown_allocation: bool,
    advertised: Option<SocketAddrV4>,
}

impl<Router: Provider> Lease<Router> {
    async fn withdraw(&mut self, endpoint: &Endpoint) {
        if let Some(address) = self.advertised.take() {
            endpoint.remove_external_addr(&address.into()).await;
        }
    }

    fn confirmed(&self) -> bool {
        self.confirmed_until
            .is_some_and(|until| until > Instant::now())
    }

    async fn close(&mut self, endpoint: &Endpoint) -> bool {
        self.withdraw(endpoint).await;
        self.confirmed_until = None;
        if self.unknown_allocation {
            return self
                .possible_until
                .is_none_or(|until| until <= Instant::now());
        }
        // A missing/foreign entry is safe too. Never delete an entry merely
        // because its external port happens to match our previous candidate.
        release_port(&self.gateway, self.local.into(), self.candidate.get())
            .await
            .is_ok()
    }

    async fn refresh(
        &mut self,
        endpoint: &Endpoint,
        timing: &Timing,
        remembered_path: &std::path::Path,
        stopping: &mut oneshot::Receiver<()>,
    ) -> Result<bool, MappingReason> {
        if self.unknown_allocation {
            if self
                .possible_until
                .is_some_and(|until| until > Instant::now())
            {
                return Err(MappingReason::PortRequest(RequestFailure::TimedOut));
            }
            self.unknown_allocation = false;
            uncertainty::clear(remembered_path);
        }
        // Query before every write so a port reassigned to another application
        // is not overwritten by an AddPortMapping renewal.
        let inspection = async {
            let ip = external_ip(&self.gateway).await?;
            let lookup = time::timeout(
                IO_TIMEOUT,
                self.gateway
                    .get_specific_port_mapping_entry(UDP, self.candidate.get()),
            )
            .await
            .map_err(|_| MappingReason::PortRequest(RequestFailure::TimedOut))?
            .map_err(super::request_failure);
            Ok::<_, MappingReason>((ip, lookup))
        };
        let (ip, lookup) = tokio::select! {
            biased;
            _ = stopping => return Ok(false),
            result = inspection => result?,
        };
        let lookup_unsupported = matches!(
            lookup,
            Err(RequestFailure::UnsupportedAction | RequestFailure::NotAuthorized)
        );
        let entry = match lookup {
            Ok(entry) => entry,
            Err(_) if lookup_unsupported => None,
            Err(error) => return Err(MappingReason::PortRequest(error)),
        };
        if entry
            .as_ref()
            .is_some_and(|entry| !owns_udp_mapping(entry, self.local.into()))
        {
            self.withdraw(endpoint).await;
            self.confirmed_until = None;
            self.possible_until = None;
            // The read proves the previous mapping is not ours. A different
            // candidate is safe; an ambiguous response never reaches here.
            self.candidate = NonZeroU16::new(rand::random_range(49152..=65535)).unwrap();
            return Err(MappingReason::PortInUse);
        }
        let started = Instant::now();
        // Do not cancel a mutating SOAP request halfway through on shutdown.
        // Its bounded response determines which exact port needs cleanup.
        let result = if lookup_unsupported && !self.confirmed() {
            // Some IGD services can allocate and renew ports but cannot query
            // individual entries. AddAny is safe only when a previous lease
            // cannot still exist. A lost allocation reply is never retried
            // until its temporary lease has expired, even after an app restart.
            if self
                .possible_until
                .is_some_and(|until| until > Instant::now())
            {
                return Err(MappingReason::PortRequest(RequestFailure::TimedOut));
            }
            uncertainty::save(
                remembered_path,
                &self.gateway,
                self.local,
                timing.lease,
                None,
                None,
            )?;
            let allocation = allocate_any_port(&self.gateway, self.local.into()).await;
            match allocation {
                Ok(port) => {
                    self.candidate = port;
                    remember(remembered_path, self);
                    Ok(())
                }
                Err(reason) => {
                    let result = Err(reason);
                    if ambiguous_request(&result)
                        || matches!(result, Err(MappingReason::ZeroExternalPort))
                    {
                        self.unknown_allocation = true;
                        self.possible_until = Some(Instant::now() + timing.lease + IO_TIMEOUT);
                    } else {
                        uncertainty::clear(remembered_path);
                    }
                    result
                }
            }
        } else {
            uncertainty::save(
                remembered_path,
                &self.gateway,
                self.local,
                timing.lease,
                Some(self.candidate),
                self.confirmed_until
                    .map(|until| until.saturating_duration_since(Instant::now())),
            )?;
            request_port(&self.gateway, self.local.into(), self.candidate.get()).await
        };
        if result.is_ok() || (!self.unknown_allocation && ambiguous_request(&result)) {
            self.possible_until = Some(Instant::now() + timing.lease);
        }
        if matches!(result, Err(MappingReason::SamePortRequired))
            && self
                .possible_until
                .is_none_or(|until| until <= Instant::now())
        {
            self.candidate = NonZeroU16::new(self.local.port()).unwrap();
        }
        result?;
        self.confirmed_until = Some(started + timing.lease);
        uncertainty::confirm(
            remembered_path,
            &self.gateway,
            self.local,
            self.candidate,
            (started + timing.lease).saturating_duration_since(Instant::now()),
            timing.lease,
        );
        let address = SocketAddrV4::new(ip, self.candidate.get());
        if self.advertised != Some(address) {
            self.withdraw(endpoint).await;
            endpoint.add_external_addr(address.into()).await;
            self.advertised = Some(address);
        }
        Ok(true)
    }
}

fn ambiguous_request(result: &Result<(), MappingReason>) -> bool {
    matches!(
        result,
        Err(MappingReason::PortRequest(
            RequestFailure::TimedOut
                | RequestFailure::RequestFailed
                | RequestFailure::InvalidResponse
        ))
    )
}

fn remember(path: &std::path::Path, lease: &Lease<impl Provider>) -> bool {
    let granted = RememberedPort {
        gateway: lease.gateway.addr.ip(),
        local_port: lease.local.port(),
        external_port: lease.candidate,
    };
    if RememberedPort::load(path).as_ref() != Some(&granted)
        && let Err(error) = serde_json::to_vec_pretty(&granted)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| crate::storage::write_atomically(path, &bytes))
    {
        eprintln!("UPnP port cache write: {error}");
        return false;
    }
    true
}

pub(super) async fn run(mut worker: Worker, mut discovery: impl Discovery) {
    let mut lease = None::<Lease<_>>;
    let mut rediscover = true;
    let mut retry = worker.timing.retry;
    let mut next_attempt = Instant::now();
    let mut last_status = None;
    let mut was_active = false;
    loop {
        let deadline = lease
            .as_ref()
            .and_then(|lease| lease.confirmed_until)
            .filter(|until| *until > Instant::now())
            .map_or(next_attempt, |until| until.min(next_attempt));
        tokio::select! {
            biased;
            _ = &mut worker.stopping => break,
            _ = worker.network_changed.notified() => { rediscover = true; }
            _ = time::sleep_until(deadline) => {}
        }
        if let Some(current) = lease.as_mut()
            && !current.confirmed()
        {
            current.withdraw(&worker.endpoint).await;
        }
        let result = async {
            let route = discovery.route()?;
            if let Some(current) = lease.as_mut()
                && (*current.local.ip() != route.0 || current.gateway.addr.ip() != route.1)
            {
                // Retire the old router's lease before opening one elsewhere.
                // If it is unreachable, its bounded temporary lease must expire.
                if !time::timeout(IO_TIMEOUT, current.close(&worker.endpoint))
                    .await
                    .unwrap_or(false)
                    && current
                        .possible_until
                        .is_some_and(|until| until > Instant::now())
                {
                    return Err(MappingReason::DefaultRouteUnavailable);
                }
                uncertainty::clear(&worker.remembered_path);
                lease = None;
                rediscover = true;
            }
            if rediscover || lease.is_none() {
                let gateway = tokio::select! {
                    biased;
                    _ = &mut worker.stopping => return Ok(false),
                    result = discovery.gateway(route) => result?,
                };
                if let Some(current) = lease.as_mut()
                    && uncertainty::service_identity(&current.gateway)
                        != uncertainty::service_identity(&gateway)
                {
                    // A router can expose several independent WAN services.
                    // Do not lose the old service handle while its lease lives.
                    if !time::timeout(IO_TIMEOUT, current.close(&worker.endpoint))
                        .await
                        .unwrap_or(false)
                        && current
                            .possible_until
                            .is_some_and(|until| until > Instant::now())
                    {
                        return Err(MappingReason::DiscoveryFailed);
                    }
                    uncertainty::clear(&worker.remembered_path);
                    lease = None;
                }
                if let Some(current) = lease.as_mut() {
                    current.gateway = gateway;
                } else {
                    let local = SocketAddrV4::new(route.0, worker.port);
                    let candidate = RememberedPort::load(&worker.remembered_path)
                        .filter(|entry| {
                            entry.gateway == gateway.addr.ip() && entry.local_port == worker.port
                        })
                        .map(|entry| entry.external_port)
                        .unwrap_or_else(|| NonZeroU16::new(worker.port).expect("bound UDP port"));
                    let uncertain = uncertainty::remaining(
                        &worker.remembered_path,
                        worker.timing.lease,
                        &gateway,
                        local,
                    );
                    let saved_candidate = uncertain.as_ref().and_then(|saved| saved.candidate);
                    let possible_until = uncertain
                        .as_ref()
                        .map(|saved| Instant::now() + saved.remaining);
                    lease = Some(Lease {
                        gateway,
                        local,
                        candidate: saved_candidate.unwrap_or(candidate),
                        confirmed_until: uncertain
                            .as_ref()
                            .and_then(|saved| saved.confirmed_remaining)
                            .map(|remaining| Instant::now() + remaining),
                        possible_until,
                        unknown_allocation: uncertain.is_some() && saved_candidate.is_none(),
                        advertised: None,
                    });
                }
                rediscover = false;
            }
            let current = lease.as_mut().expect("discovered lease candidate");
            // Save the selected port before writing to the gateway. If a reply
            // is lost (or the process stops), the next run probes this port
            // instead of opening an unrelated second mapping.
            if !remember(&worker.remembered_path, current) {
                return Err(MappingReason::PortRequest(RequestFailure::RequestFailed));
            }
            if !current
                .refresh(
                    &worker.endpoint,
                    &worker.timing,
                    &worker.remembered_path,
                    &mut worker.stopping,
                )
                .await?
            {
                return Ok(false);
            }
            remember(&worker.remembered_path, current);
            Ok(true)
        }
        .await;
        let status = match result {
            Ok(false) => break,
            Ok(true) => {
                was_active = true;
                retry = worker.timing.retry;
                next_attempt = Instant::now() + worker.timing.renewal;
                let current = lease.as_ref().expect("refreshed lease");
                Some(PortMappingStatus::Active {
                    external: current.advertised.expect("published lease"),
                    local: current.local,
                })
            }
            Err(reason) => {
                next_attempt = Instant::now() + retry;
                retry = (retry * 2).min(worker.timing.retry_max);
                rediscover = true;
                if lease
                    .as_ref()
                    .is_some_and(|current| current.confirmed() && current.advertised.is_some())
                {
                    None
                } else {
                    if let Some(current) = lease.as_mut() {
                        current.withdraw(&worker.endpoint).await;
                    }
                    Some(PortMappingStatus::Unavailable(if was_active {
                        MappingFailure::Renew(reason)
                    } else {
                        MappingFailure::Open(reason)
                    }))
                }
            }
        };
        if let Some(status) = status
            && !last_status
                .as_ref()
                .is_some_and(|last| same_status(last, &status))
        {
            last_status = Some(status.clone());
            let _ = worker.status.send(status);
        }
    }
    if let Some(mut current) = lease
        && time::timeout(IO_TIMEOUT, current.close(&worker.endpoint))
            .await
            .unwrap_or(false)
    {
        uncertainty::clear(&worker.remembered_path);
    }
}

fn same_status(first: &PortMappingStatus, second: &PortMappingStatus) -> bool {
    match (first, second) {
        (PortMappingStatus::Pending, PortMappingStatus::Pending) => true,
        (
            PortMappingStatus::Active {
                external: first_external,
                local: first_local,
            },
            PortMappingStatus::Active {
                external: second_external,
                local: second_local,
            },
        ) => first_external == second_external && first_local == second_local,
        (PortMappingStatus::Unavailable(first), PortMappingStatus::Unavailable(second)) => {
            first == second
        }
        _ => false,
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests;
mod uncertainty;
