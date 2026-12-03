use super::*;
use igd_next::RequestError;
use std::{
    collections::HashMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Default)]
struct Scenario {
    discovery_failures: usize,
    discoveries: usize,
    unsupported_lookup: bool,
    lose_allocation_reply: bool,
    lose_renewal_reply: bool,
    external_unavailable: bool,
    stall_external: bool,
    reads: usize,
    writes: Vec<u16>,
    allocations: usize,
    own_ports: Vec<u16>,
    removed: Vec<u16>,
    foreign_port: Option<u16>,
    max_owned: usize,
    change_wan_service: bool,
}

fn scenarios() -> &'static Mutex<HashMap<String, Arc<Mutex<Scenario>>>> {
    static SCENARIOS: OnceLock<Mutex<HashMap<String, Arc<Mutex<Scenario>>>>> = OnceLock::new();
    SCENARIOS.get_or_init(Default::default)
}

#[derive(Clone)]
struct TestRouter;

impl Provider for TestRouter {
    async fn send_async(url: &str, action: &str, body: &str) -> Result<String, RequestError> {
        let scenario = scenarios().lock().unwrap()[url].clone();
        let stall =
            action.contains("#GetExternalIPAddress") && scenario.lock().unwrap().stall_external;
        if stall {
            scenario.lock().unwrap().reads += 1;
            return std::future::pending().await;
        }
        let mut state = scenario.lock().unwrap();
        let response = if action.contains("#GetExternalIPAddress") {
            state.reads += 1;
            if state.external_unavailable {
                return Err(RequestError::IoError(std::io::ErrorKind::TimedOut.into()));
            }
            "<GetExternalIPAddressResponse><NewExternalIPAddress>93.184.215.14</NewExternalIPAddress></GetExternalIPAddressResponse>".to_owned()
        } else if action.contains("#GetSpecificPortMappingEntry") {
            if state.unsupported_lookup {
                return Err(RequestError::ErrorCode(401, "Unsupported".into()));
            }
            let port = external_port(body);
            if state.own_ports.contains(&port) || state.foreign_port == Some(port) {
                let description = if state.foreign_port == Some(port) {
                    "Other app"
                } else {
                    "Campfire room"
                };
                format!(
                    "<GetSpecificPortMappingEntryResponse><NewInternalPort>45678</NewInternalPort><NewInternalClient>192.168.1.7</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>{description}</NewPortMappingDescription><NewLeaseDuration>120</NewLeaseDuration></GetSpecificPortMappingEntryResponse>"
                )
            } else {
                return Err(RequestError::ErrorCode(714, "NoSuchEntryInArray".into()));
            }
        } else if action.contains("#AddAnyPortMapping") {
            state.allocations += 1;
            let port = 62000 + state.allocations as u16;
            state.own_ports.push(port);
            state.max_owned = state.max_owned.max(state.own_ports.len());
            if state.lose_allocation_reply {
                state.lose_allocation_reply = false;
                return Err(RequestError::IoError(std::io::ErrorKind::TimedOut.into()));
            }
            format!(
                "<AddAnyPortMappingResponse><NewReservedPort>{port}</NewReservedPort></AddAnyPortMappingResponse>"
            )
        } else if action.contains("#AddPortMapping") {
            let port = external_port(body);
            assert_ne!(
                state.foreign_port,
                Some(port),
                "foreign mapping was overwritten"
            );
            assert!(body.contains("<NewLeaseDuration>180</NewLeaseDuration>"));
            state.writes.push(port);
            if !state.own_ports.contains(&port) {
                state.own_ports.push(port);
            }
            state.max_owned = state.max_owned.max(state.own_ports.len());
            if state.lose_renewal_reply && state.writes.len() == 2 {
                state.lose_renewal_reply = false;
                return Err(RequestError::IoError(std::io::ErrorKind::TimedOut.into()));
            }
            "<AddPortMappingResponse/>".to_owned()
        } else {
            assert!(action.contains("#DeletePortMapping"));
            let port = external_port(body);
            assert_ne!(state.foreign_port, Some(port));
            state.removed.push(port);
            state.own_ports.retain(|candidate| *candidate != port);
            "<DeletePortMappingResponse/>".to_owned()
        };
        Ok(format!("<Envelope><Body>{response}</Body></Envelope>"))
    }
}

fn external_port(body: &str) -> u16 {
    body.split("<NewExternalPort>")
        .nth(1)
        .unwrap()
        .split('<')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

struct TestDiscovery {
    gateway: Gateway<TestRouter>,
    scenario: Arc<Mutex<Scenario>>,
}

impl Discovery for TestDiscovery {
    type Router = TestRouter;
    fn route(&self) -> Result<(Ipv4Addr, Ipv4Addr), MappingReason> {
        Ok((Ipv4Addr::new(192, 168, 1, 7), Ipv4Addr::new(192, 168, 1, 1)))
    }
    async fn gateway(
        &mut self,
        _: (Ipv4Addr, Ipv4Addr),
    ) -> Result<Gateway<TestRouter>, MappingReason> {
        let mut scenario = self.scenario.lock().unwrap();
        scenario.discoveries += 1;
        if scenario.discovery_failures > 0 {
            scenario.discovery_failures -= 1;
            return Err(MappingReason::DiscoveryTimedOut);
        }
        let mut gateway = self.gateway.clone();
        if scenario.change_wan_service && scenario.discoveries > 1 {
            gateway.service_type = "urn:schemas-upnp-org:service:WANIPConnection:3".into();
        }
        Ok(gateway)
    }
}

struct Fixture {
    endpoint: Endpoint,
    path: PathBuf,
    url: String,
    gateway: Gateway<TestRouter>,
    scenario: Arc<Mutex<Scenario>>,
}

impl Fixture {
    async fn new(scenario: Scenario) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = crate::storage::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .join(format!("upnp-lifecycle-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        let control = format!("/control/{id}");
        let url = format!("http://192.168.1.1:5000{control}");
        let scenario = Arc::new(Mutex::new(scenario));
        scenarios()
            .lock()
            .unwrap()
            .insert(url.clone(), scenario.clone());
        let fields = [
            "NewExternalPort",
            "NewProtocol",
            "NewInternalClient",
            "NewInternalPort",
            "NewLeaseDuration",
        ];
        let gateway = Gateway {
            addr: "192.168.1.1:5000".parse().unwrap(),
            root_url: "/".into(),
            control_url: control,
            control_schema_url: "/schema".into(),
            control_schema: [
                "AddAnyPortMapping",
                "AddPortMapping",
                "GetSpecificPortMappingEntry",
                "DeletePortMapping",
                "GetExternalIPAddress",
            ]
            .into_iter()
            .map(|action| {
                (
                    action.to_owned(),
                    fields.iter().map(ToString::to_string).collect(),
                )
            })
            .collect(),
            service_type: "urn:schemas-upnp-org:service:WANIPConnection:2".into(),
            provider: TestRouter,
        };
        let endpoint = crate::room::loopback_endpoint_builder()
            .unwrap()
            .bind()
            .await
            .unwrap();
        Self {
            endpoint,
            path,
            url,
            gateway,
            scenario,
        }
    }

    fn start(
        &self,
    ) -> (
        oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
        std::sync::mpsc::Receiver<PortMappingStatus>,
    ) {
        let (stop, stopping) = oneshot::channel();
        let (status, receiver) = std::sync::mpsc::channel();
        let worker = Worker {
            endpoint: self.endpoint.clone(),
            port: 45678,
            remembered_path: self.path.join("room-upnp-port.json"),
            status,
            stopping,
            network_changed: Arc::new(Notify::new()),
            timing: Timing {
                lease: Duration::from_millis(300),
                renewal: Duration::from_millis(40),
                retry: Duration::from_millis(10),
                retry_max: Duration::from_millis(20),
            },
        };
        let discovery = TestDiscovery {
            gateway: self.gateway.clone(),
            scenario: self.scenario.clone(),
        };
        (stop, tokio::spawn(run(worker, discovery)), receiver)
    }

    async fn until(&self, predicate: impl Fn(&Scenario) -> bool) {
        time::timeout(Duration::from_secs(3), async {
            while !predicate(&self.scenario.lock().unwrap()) {
                time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("router lifecycle did not reach expected state");
    }

    async fn cleanup(self) {
        self.endpoint.close().await;
        scenarios().lock().unwrap().remove(&self.url);
        let diagnostics = crate::storage::initialize()
            .unwrap()
            .settings
            .join("Diagnostics")
            .canonicalize()
            .unwrap();
        assert!(self.path.canonicalize().unwrap().starts_with(diagnostics));
        std::fs::remove_dir_all(self.path).unwrap();
    }
}

async fn stop(sender: oneshot::Sender<()>, worker: tokio::task::JoinHandle<()>) {
    let _ = sender.send(());
    time::timeout(Duration::from_secs(2), worker)
        .await
        .expect("shutdown stalled")
        .unwrap();
}

pub(crate) async fn temporary_mapping_retries_discovery_and_renewal_without_duplicates() {
    let fixture = Fixture::new(Scenario {
        discovery_failures: 1,
        lose_renewal_reply: true,
        foreign_port: Some(45678),
        ..Scenario::default()
    })
    .await;
    let (stopping, worker, statuses) = fixture.start();
    fixture.until(|state| state.writes.len() >= 3).await;
    let statuses: Vec<_> = statuses.try_iter().collect();
    assert!(statuses.iter().any(|status| matches!(
        status,
        PortMappingStatus::Unavailable(MappingFailure::Open(_))
    )));
    assert!(
        statuses
            .iter()
            .any(|status| matches!(status, PortMappingStatus::Active { .. }))
    );
    assert!(!statuses.iter().any(|status| matches!(
        status,
        PortMappingStatus::Unavailable(MappingFailure::Renew(_))
    )));
    stop(stopping, worker).await;
    {
        let state = fixture.scenario.lock().unwrap();
        assert_eq!(state.allocations, 0);
        assert_eq!(state.max_owned, 1);
        assert!(state.writes.iter().all(|port| *port == state.writes[0]));
        assert_eq!(state.removed, vec![state.writes[0]]);
        assert!(state.own_ports.is_empty());
        assert_eq!(state.foreign_port, Some(45678));
    }
    fixture.cleanup().await;

    let fixture = Fixture::new(Scenario {
        lose_renewal_reply: true,
        change_wan_service: true,
        ..Scenario::default()
    })
    .await;
    let (stopping, worker, _) = fixture.start();
    fixture.until(|state| state.writes.len() >= 3).await;
    assert_eq!(
        fixture.scenario.lock().unwrap().removed.len(),
        1,
        "old WAN service lease was not retired before opening another"
    );
    stop(stopping, worker).await;
    assert_eq!(fixture.scenario.lock().unwrap().max_owned, 1);
    fixture.cleanup().await;
}

pub(crate) async fn unsupported_lookup_and_lost_allocation_do_not_create_extra_leases_after_restart()
 {
    for lost_reply in [false, true] {
        let fixture = Fixture::new(Scenario {
            unsupported_lookup: true,
            lose_allocation_reply: lost_reply,
            ..Scenario::default()
        })
        .await;
        let (stopping, worker, _) = fixture.start();
        fixture.until(|state| state.allocations == 1).await;
        time::sleep(Duration::from_millis(25)).await;
        stop(stopping, worker).await;
        let (stopping, worker, statuses) = fixture.start();
        time::sleep(Duration::from_millis(100)).await;
        if !lost_reply {
            assert!(
                statuses
                    .try_iter()
                    .any(|status| matches!(status, PortMappingStatus::Active { .. }))
            );
        }
        stop(stopping, worker).await;
        {
            let state = fixture.scenario.lock().unwrap();
            assert_eq!(state.allocations, 1, "restart allocated another port");
            assert_eq!(state.max_owned, 1);
            assert!(state.removed.is_empty(), "unverified entry was deleted");
            assert!(state.writes.iter().all(|port| *port == 62001));
        }
        fixture.cleanup().await;
    }
}

pub(crate) async fn expired_mapping_is_withdrawn_and_shutdown_cancels_read_only_requests() {
    let fixture = Fixture::new(Scenario::default()).await;
    let (stopping, worker, statuses) = fixture.start();
    fixture.until(|state| !state.writes.is_empty()).await;
    time::sleep(Duration::from_millis(10)).await;
    fixture.scenario.lock().unwrap().external_unavailable = true;
    time::sleep(Duration::from_millis(350)).await;
    assert!(statuses.try_iter().any(|status| matches!(
        status,
        PortMappingStatus::Unavailable(MappingFailure::Renew(_))
    )));
    assert!(
        !fixture
            .endpoint
            .addr()
            .ip_addrs()
            .any(|address| address.ip() == Ipv4Addr::new(93, 184, 215, 14))
    );
    fixture.scenario.lock().unwrap().external_unavailable = false;
    fixture.until(|state| state.writes.len() >= 2).await;
    stop(stopping, worker).await;
    fixture.cleanup().await;

    let fixture = Fixture::new(Scenario {
        stall_external: true,
        ..Scenario::default()
    })
    .await;
    let (stopping, worker, _) = fixture.start();
    fixture.until(|state| state.reads > 0).await;
    stop(stopping, worker).await;
    assert!(fixture.scenario.lock().unwrap().writes.is_empty());
    fixture.cleanup().await;
}
