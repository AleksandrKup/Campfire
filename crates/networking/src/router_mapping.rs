use super::room::PortMappingStatus;
use anyhow::Result;
#[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
use anyhow::ensure;
#[cfg(any(windows, target_os = "linux"))]
use campfire_application::network_settings::binding::AdapterFailure;
use campfire_application::network_settings::upnp::{MappingFailure, MappingReason, RequestFailure};
use igd_next::{
    AddAnyPortError, AddPortError, GatewayIpVersion, GetExternalIpError, PortMappingEntry,
    PortMappingProtocol, RequestError, SearchError, SearchOptions,
    aio::{
        Gateway, Provider,
        tokio::{Tokio, search_gateways},
    },
};
use iroh::Endpoint;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};
use tokio::{sync::oneshot, task::JoinHandle, time};

const LEASE_SECONDS: u32 = 180;
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(6);
const IO_TIMEOUT: Duration = Duration::from_secs(4);
const DESCRIPTION: &str = "Campfire room";
const UDP: PortMappingProtocol = PortMappingProtocol::UDP;

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct RememberedPort {
    gateway: IpAddr,
    local_port: u16,
    external_port: NonZeroU16,
}

impl RememberedPort {
    fn load(path: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(1025)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > 1024 {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    }
}

pub(super) struct RouterMapping {
    stop: Option<oneshot::Sender<()>>,
    worker: JoinHandle<()>,
    status: Receiver<PortMappingStatus>,
}

impl RouterMapping {
    pub(super) fn start(endpoint: Endpoint, port: u16, settings: &Path) -> Self {
        let (stop, stopping) = oneshot::channel();
        let (changes, status) = mpsc::channel();
        let path = settings.join("room-upnp-port.json");
        let worker = tokio::spawn(run(endpoint, port, path, changes, stopping));
        Self {
            stop: Some(stop),
            worker,
            status,
        }
    }

    pub(super) fn updated_status(&self) -> Option<PortMappingStatus> {
        self.status.try_iter().last()
    }

    pub(super) fn request_stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    pub(super) async fn finish(self) {
        let _ = self.worker.await;
    }
}

fn gateway_ipv4(interface: &netdev::Interface) -> Result<Ipv4Addr, MappingReason> {
    interface
        .gateway
        .as_ref()
        .and_then(|gateway| gateway.ipv4.first())
        .copied()
        .ok_or(MappingReason::NoGatewayIpv4)
}

fn router_route() -> Result<(Ipv4Addr, Ipv4Addr), MappingReason> {
    #[cfg(any(windows, target_os = "linux"))]
    if let Some(adapter) =
        super::vpn_bypass::active().map_err(|reason| MappingReason::Adapter(reason.clone()))?
    {
        // Query the selected adapter and ignore the system default VPN route.
        let interface = netdev::get_interfaces()
            .into_iter()
            .find(|interface| interface.index == adapter.index.get())
            .ok_or_else(|| {
                MappingReason::Adapter(AdapterFailure::Unavailable(adapter.name.clone()))
            })?;
        return Ok((adapter.ipv4, gateway_ipv4(&interface)?));
    }
    let interface =
        netdev::get_default_interface().map_err(|_| MappingReason::DefaultRouteUnavailable)?;
    use netdev::interface::types::InterfaceType;
    if !matches!(
        interface.if_type,
        InterfaceType::Ethernet | InterfaceType::Wireless80211
    ) {
        return Err(MappingReason::UnsupportedRoute);
    }
    let source = interface
        .ipv4
        .first()
        .ok_or(MappingReason::NoAdapterIpv4)?
        .addr();
    Ok((source, gateway_ipv4(&interface)?))
}

async fn discover_router(
    source: Ipv4Addr,
    expected_router: Ipv4Addr,
) -> Result<(Gateway<Tokio>, Ipv4Addr), MappingReason> {
    let mut options = SearchOptions::default();
    options.bind_addr = (source, 0).into();
    options.gateway_ip_version = GatewayIpVersion::V4;
    options.expected_responder = Some(expected_router.into());
    options.timeout = Some(DISCOVERY_TIMEOUT);
    let gateways = search_gateways(options)
        .await
        .map_err(|error| match error {
            SearchError::NoResponseWithinTimeout => MappingReason::DiscoveryTimedOut,
            SearchError::NoWanService => MappingReason::NoWanService,
            SearchError::IoError(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                MappingReason::DiscoveryTimedOut
            }
            _ => MappingReason::DiscoveryFailed,
        })?;
    select_wan_service(gateways).await
}

async fn select_wan_service<Router: Provider>(
    gateways: Vec<Gateway<Router>>,
) -> Result<(Gateway<Router>, Ipv4Addr), MappingReason> {
    let mut address_error = None;
    let mut mapping_error = None;
    for mut gateway in gateways {
        if let Err(error) = check_temporary_mapping_support(&mut gateway) {
            mapping_error.get_or_insert(error);
            continue;
        }
        match external_ip(&gateway).await {
            Ok(ip) => return Ok((gateway, ip)),
            Err(error) => {
                address_error.get_or_insert(error);
            }
        }
    }
    Err(address_error
        .or(mapping_error)
        .unwrap_or(MappingReason::NoWanService))
}

fn check_temporary_mapping_support(
    gateway: &mut Gateway<impl Provider>,
) -> Result<(), MappingReason> {
    let supports = |action, fields: &[&str]| {
        gateway.control_schema.get(action).is_some_and(|schema| {
            fields
                .iter()
                .all(|field| schema.iter().any(|name| name == field))
        })
    };
    let add_fields = [
        "NewExternalPort",
        "NewProtocol",
        "NewInternalPort",
        "NewInternalClient",
        "NewLeaseDuration",
    ];
    if !supports("AddPortMapping", &add_fields)
        || !supports("DeletePortMapping", &["NewExternalPort", "NewProtocol"])
    {
        return Err(MappingReason::TemporaryLeaseUnsupported);
    }
    if !supports("AddAnyPortMapping", &add_fields) {
        gateway.control_schema.remove("AddAnyPortMapping");
    }
    Ok(())
}

fn public_ipv4(address: IpAddr) -> Result<Ipv4Addr, MappingReason> {
    let IpAddr::V4(address) = address else {
        return Err(MappingReason::ExternalIpv4Unavailable);
    };
    let [first, second, ..] = address.octets();
    if first == 0
        || first >= 224
        || address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_documentation()
        || (first == 100 && (64..=127).contains(&second))
    {
        return Err(MappingReason::ExternalIpv4NotPublic);
    }
    Ok(address)
}

fn request_failure(error: RequestError) -> RequestFailure {
    match error {
        RequestError::IoError(error) if error.kind() == std::io::ErrorKind::TimedOut => {
            RequestFailure::TimedOut
        }
        RequestError::HyperError(error) if error.is_timeout() => RequestFailure::TimedOut,
        RequestError::InvalidResponse(_) | RequestError::Utf8Error(_) => {
            RequestFailure::InvalidResponse
        }
        RequestError::UnsupportedAction(_) | RequestError::ErrorCode(401, _) => {
            RequestFailure::UnsupportedAction
        }
        RequestError::ErrorCode(code, _) => RequestFailure::RequestRejected(code),
        _ => RequestFailure::RequestFailed,
    }
}

fn port_request_failure(error: RequestError) -> MappingReason {
    // AddAnyPortMapping can forward IGD faults that AddPortMapping already classifies.
    match error {
        RequestError::ErrorCode(725, _) => MappingReason::TemporaryLeaseUnsupported,
        RequestError::ErrorCode(718, _) => MappingReason::PortInUse,
        RequestError::ErrorCode(724, _) => MappingReason::SamePortRequired,
        error => MappingReason::PortRequest(request_failure(error)),
    }
}

async fn external_ip(gateway: &Gateway<impl Provider>) -> Result<Ipv4Addr, MappingReason> {
    let address = time::timeout(IO_TIMEOUT, gateway.get_external_ip())
        .await
        .map_err(|_| MappingReason::ExternalIp(RequestFailure::TimedOut))?
        .map_err(|error| {
            MappingReason::ExternalIp(match error {
                GetExternalIpError::ActionNotAuthorized => RequestFailure::NotAuthorized,
                GetExternalIpError::RequestError(error) => request_failure(error),
            })
        })?;
    public_ipv4(address)
}

fn owns_udp_mapping(entry: &PortMappingEntry, local: SocketAddr) -> bool {
    entry.internal_client.parse::<IpAddr>() == Ok(local.ip())
        && entry.internal_port == local.port()
        && entry.port_mapping_description == DESCRIPTION
        && entry.lease_duration > 0
}

async fn request_port(
    gateway: &Gateway<impl Provider>,
    local: SocketAddr,
    port: u16,
) -> Result<(), MappingReason> {
    time::timeout(
        IO_TIMEOUT,
        gateway.add_port(UDP, port, local, LEASE_SECONDS, DESCRIPTION),
    )
    .await
    .map_err(|_| MappingReason::PortRequest(RequestFailure::TimedOut))?
    .map_err(|error| match error {
        AddPortError::ActionNotAuthorized => {
            MappingReason::PortRequest(RequestFailure::NotAuthorized)
        }
        AddPortError::PortInUse => MappingReason::PortInUse,
        AddPortError::SamePortValuesRequired => MappingReason::SamePortRequired,
        AddPortError::OnlyPermanentLeasesSupported => MappingReason::TemporaryLeaseUnsupported,
        AddPortError::RequestError(error) => port_request_failure(error),
        AddPortError::DescriptionTooLong => {
            MappingReason::PortRequest(RequestFailure::RequestRejected(605))
        }
        AddPortError::InternalPortZeroInvalid | AddPortError::ExternalPortZeroInvalid => {
            MappingReason::PortRequest(RequestFailure::RequestFailed)
        }
    })
}

async fn reserve_port(
    gateway: &Gateway<impl Provider>,
    local: SocketAddr,
    preferred: Option<NonZeroU16>,
) -> Result<NonZeroU16, MappingReason> {
    if let Some(port) = preferred {
        let lookup = time::timeout(
            IO_TIMEOUT,
            gateway.get_specific_port_mapping_entry(UDP, port.get()),
        )
        .await;
        let can_reuse = match lookup {
            Ok(Ok(None)) => true,
            Ok(Ok(Some(entry))) => owns_udp_mapping(&entry, local),
            _ => false,
        };
        if can_reuse {
            match request_port(gateway, local, port.get()).await {
                Ok(()) => return Ok(port),
                Err(MappingReason::PortInUse | MappingReason::SamePortRequired) => {}
                Err(reason) => return Err(reason),
            }
        }
    }
    // A zero lease is permanent. Never retry with one.
    let port = time::timeout(
        IO_TIMEOUT,
        gateway.add_any_port(UDP, local, LEASE_SECONDS, DESCRIPTION),
    )
    .await
    .map_err(|_| MappingReason::PortRequest(RequestFailure::TimedOut))?
    .map_err(|error| match error {
        AddAnyPortError::ActionNotAuthorized => {
            MappingReason::PortRequest(RequestFailure::NotAuthorized)
        }
        AddAnyPortError::OnlyPermanentLeasesSupported => MappingReason::TemporaryLeaseUnsupported,
        AddAnyPortError::ExternalPortInUse => MappingReason::PortInUse,
        AddAnyPortError::NoPortsAvailable => MappingReason::NoPortsAvailable,
        AddAnyPortError::RequestError(error) => port_request_failure(error),
        AddAnyPortError::DescriptionTooLong => {
            MappingReason::PortRequest(RequestFailure::RequestRejected(605))
        }
        AddAnyPortError::InternalPortZeroInvalid => {
            MappingReason::PortRequest(RequestFailure::RequestFailed)
        }
    })?;
    NonZeroU16::new(port).ok_or(MappingReason::ZeroExternalPort)
}

async fn release_port(
    gateway: &Gateway<impl Provider>,
    local: SocketAddr,
    port: u16,
) -> Result<()> {
    let entry = time::timeout(
        IO_TIMEOUT,
        gateway.get_specific_port_mapping_entry(UDP, port),
    )
    .await??;
    if !entry.is_some_and(|entry| owns_udp_mapping(&entry, local)) {
        return Ok(());
    }
    time::timeout(IO_TIMEOUT, gateway.remove_port(UDP, port)).await??;
    Ok(())
}

async fn run(
    endpoint: Endpoint,
    port: u16,
    remembered_path: PathBuf,
    status: Sender<PortMappingStatus>,
    mut stopping: oneshot::Receiver<()>,
) {
    let discovery = async {
        let (source, expected_router) = router_route()?;
        let (gateway, ip) = discover_router(source, expected_router).await?;
        let local = SocketAddrV4::new(source, port);
        Ok::<_, MappingReason>((gateway, local, ip))
    };
    let discovered = tokio::select! {
        biased;
        _ = &mut stopping => return,
        result = discovery => result,
    };
    let result = async {
        let (gateway, local, ip) = discovered?;
        let cached = RememberedPort::load(&remembered_path);
        let preferred = cached
            .as_ref()
            .filter(|entry| entry.gateway == gateway.addr.ip() && entry.local_port == local.port())
            .map(|entry| entry.external_port);
        let external_port = reserve_port(&gateway, local.into(), preferred).await?;
        let granted = RememberedPort {
            gateway: gateway.addr.ip(),
            local_port: local.port(),
            external_port,
        };
        if cached.as_ref() != Some(&granted)
            && let Err(error) = serde_json::to_vec_pretty(&granted)
                .map_err(anyhow::Error::from)
                .and_then(|data| crate::storage::write_atomically(&remembered_path, &data))
        {
            eprintln!("UPnP port cache write: {error}");
        }
        Ok::<_, MappingReason>((gateway, local, SocketAddrV4::new(ip, external_port.get())))
    }
    .await;
    let (gateway, local, mut address) = match result {
        Ok(result) => result,
        Err(reason) => {
            let _ = status.send(PortMappingStatus::Unavailable(MappingFailure::Open(reason)));
            return;
        }
    };
    endpoint.add_external_addr(address.into()).await;
    let _ = status.send(PortMappingStatus::Active {
        external: address,
        local,
    });
    let renewal_error = loop {
        tokio::select! {
            biased;
            _ = &mut stopping => break None,
            _ = time::sleep(Duration::from_secs(u64::from(LEASE_SECONDS / 3))) => {}
        }
        let renewal = async {
            let ip = external_ip(&gateway).await?;
            request_port(&gateway, local.into(), address.port()).await?;
            Ok::<_, MappingReason>(SocketAddrV4::new(ip, address.port()))
        }
        .await;
        match renewal {
            Ok(updated) if updated != address => {
                endpoint.remove_external_addr(&address.into()).await;
                address = updated;
                endpoint.add_external_addr(address.into()).await;
                let _ = status.send(PortMappingStatus::Active {
                    external: address,
                    local,
                });
            }
            Ok(_) => {}
            Err(error) => break Some(error),
        }
    };
    endpoint.remove_external_addr(&address.into()).await;
    if let Some(reason) = renewal_error {
        let _ = status.send(PortMappingStatus::Unavailable(MappingFailure::Renew(
            reason,
        )));
    }
    let _ = release_port(&gateway, local.into(), address.port()).await;
}

#[cfg(feature = "test-support")]
pub(crate) fn rejects_shared_private_and_special_router_addresses() {
    for address in [
        "100.64.0.1",
        "100.127.255.254",
        "192.168.1.1",
        "10.0.0.1",
        "127.0.0.1",
        "224.0.0.1",
        "0.0.0.0",
    ] {
        assert_eq!(
            public_ipv4(address.parse().unwrap()),
            Err(MappingReason::ExternalIpv4NotPublic),
            "{address}"
        );
    }
    assert_eq!(
        public_ipv4("::1".parse().unwrap()),
        Err(MappingReason::ExternalIpv4Unavailable)
    );
    assert!(public_ipv4("93.184.215.14".parse().unwrap()).is_ok());
}

#[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
pub(crate) async fn selected_physical_adapter_discovers_upnp_gateway() -> Result<()> {
    let adapter = super::vpn_bypass::connected_test_adapter()?;
    super::vpn_bypass::configure(Some(&adapter));
    let (source, router) = router_route()?;
    let (gateway, _) = discover_router(source, router).await?;
    assert_eq!(gateway.addr.ip(), IpAddr::V4(router));
    Ok(())
}

#[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
pub(crate) async fn physical_router_reuses_a_temporary_port_after_release() -> Result<()> {
    let adapter = super::vpn_bypass::connected_test_adapter()?;
    super::vpn_bypass::configure(Some(&adapter));
    let (source, router) = router_route()?;
    let (gateway, _) = discover_router(source, router).await?;
    let socket = std::net::UdpSocket::bind((source, 0))?;
    let local = socket.local_addr()?;

    let first = reserve_port(&gateway, local, None).await?;
    verify_and_release_test_mapping(&gateway, local, first).await?;
    let reopened = reserve_port(&gateway, local, Some(first)).await?;
    verify_and_release_test_mapping(&gateway, local, reopened).await?;
    ensure!(
        reopened == first,
        "Router did not reopen the previous external port"
    );
    Ok(())
}

#[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
async fn verify_and_release_test_mapping(
    gateway: &Gateway<Tokio>,
    local: SocketAddr,
    port: NonZeroU16,
) -> Result<()> {
    let entry = time::timeout(
        IO_TIMEOUT,
        gateway.get_specific_port_mapping_entry(UDP, port.get()),
    )
    .await;
    release_port(gateway, local, port.get()).await?;
    ensure!(
        entry??.is_some_and(|entry| owns_udp_mapping(&entry, local)),
        "Router did not report the temporary mapping"
    );
    ensure!(
        time::timeout(
            IO_TIMEOUT,
            gateway.get_specific_port_mapping_entry(UDP, port.get()),
        )
        .await??
        .is_none(),
        "Router still reports the mapping after removal"
    );
    Ok(())
}

#[cfg(feature = "test-support")]
pub(crate) async fn selects_another_wan_service_after_an_empty_external_address() -> Result<()> {
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::{TcpListener, UdpSocket},
    };

    let http = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let ssdp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let ssdp_without_wan = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let broadcast_address = ssdp.local_addr()?;
    let broadcast_without_wan = ssdp_without_wan.local_addr()?;
    let http_address = http.local_addr()?;
    let responder = tokio::spawn(async move {
        for (socket, descriptor) in [(ssdp, "root.xml"), (ssdp_without_wan, "no-wan.xml")] {
            let (_, client) = socket.recv_from(&mut [0; 1024]).await?;
            let reply =
                format!("HTTP/1.1 200 OK\r\nLOCATION: http://{http_address}/{descriptor}\r\n\r\n");
            socket.send_to(reply.as_bytes(), client).await?;
        }
        Ok::<_, std::io::Error>(())
    });
    let server = tokio::spawn(async move {
        let actions: [(&str, &[&str]); 3] = [
            ("GetExternalIPAddress", &[]),
            (
                "AddPortMapping",
                &[
                    "NewExternalPort",
                    "NewProtocol",
                    "NewInternalPort",
                    "NewInternalClient",
                    "NewLeaseDuration",
                ],
            ),
            ("DeletePortMapping", &["NewExternalPort", "NewProtocol"]),
        ];
        let action_list: String = actions
            .into_iter()
            .map(|(action, arguments)| {
                let fields: String = arguments
                    .iter()
                    .map(|name| {
                        format!("<argument><name>{name}</name><direction>in</direction></argument>")
                    })
                    .collect();
                format!(
                    "<action><name>{action}</name><argumentList>{fields}</argumentList></action>"
                )
            })
            .collect();
        let schema = format!("<scpd><actionList>{action_list}</actionList></scpd>");
        let description = ["WANIPConnection", "WANPPPConnection"].map(|service| {
            format!("<service><serviceType>urn:schemas-upnp-org:service:{service}:1</serviceType><SCPDURL>/schema.xml</SCPDURL><controlURL>/{service}</controlURL></service>")
        }).concat();
        let description =
            format!("<root><device><serviceList>{description}</serviceList></device></root>");
        for _ in 0..7 {
            let (socket, _) = http.accept().await?;
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            socket.read_line(&mut line).await?;
            let request_target = line.split_ascii_whitespace().nth(1).unwrap().to_owned();
            let mut body_length = 0;
            loop {
                line.clear();
                if socket.read_line(&mut line).await? == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    body_length = value.trim().parse().unwrap();
                }
            }
            socket.read_exact(&mut vec![0; body_length]).await?;
            let body = match request_target.as_str() {
                "/root.xml" => description.clone(),
                "/no-wan.xml" => "<root><device><serviceList/></device></root>".into(),
                "/schema.xml" => schema.clone(),
                "/WANIPConnection" | "/WANPPPConnection" => {
                    let ip = if request_target == "/WANPPPConnection" {
                        "93.184.215.14"
                    } else {
                        ""
                    };
                    format!(
                        "<Envelope><Body><GetExternalIPAddressResponse><NewExternalIPAddress>{ip}</NewExternalIPAddress></GetExternalIPAddressResponse></Body></Envelope>"
                    )
                }
                _ => anyhow::bail!("Unexpected mock request {request_target}"),
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await?;
            socket.shutdown().await?;
        }
        Ok::<_, anyhow::Error>(())
    });

    let verify = async {
        let options = |broadcast| {
            let mut options = SearchOptions::default();
            options.bind_addr = (Ipv4Addr::LOCALHOST, 0).into();
            options.broadcast_address = broadcast;
            options.expected_responder = Some(Ipv4Addr::LOCALHOST.into());
            options.allowed_gateway_ips.push(Ipv4Addr::LOCALHOST.into());
            options.timeout = Some(Duration::from_secs(2));
            options
        };
        let gateways = search_gateways(options(broadcast_address)).await?;
        assert_eq!(gateways.len(), 2);
        assert_eq!(
            external_ip(&gateways[0]).await.unwrap_err(),
            MappingReason::ExternalIp(RequestFailure::InvalidResponse)
        );
        let (gateway, ip) = select_wan_service(gateways).await?;
        assert!(gateway.service_type.contains("WANPPPConnection"));
        assert_eq!(ip, Ipv4Addr::new(93, 184, 215, 14));
        assert!(matches!(
            search_gateways(options(broadcast_without_wan)).await,
            Err(SearchError::NoWanService)
        ));
        responder.await??;
        server.await??;
        Ok::<_, anyhow::Error>(())
    };
    time::timeout(Duration::from_secs(10), verify).await?
}

#[cfg(feature = "test-support")]
pub(crate) async fn requests_a_temporary_udp_lease_and_releases_the_granted_port() {
    #[derive(Clone)]
    struct TestRouter;

    impl Provider for TestRouter {
        async fn send_async(
            url: &str,
            action: &str,
            body: &str,
        ) -> Result<String, igd_next::RequestError> {
            assert_eq!(url, "http://192.168.1.1:5000/control");
            let response = if action.ends_with("#GetExternalIPAddress\"") {
                "<Fault><detail><UPnPError><errorCode>606</errorCode><errorDescription>private router text</errorDescription></UPnPError></detail></Fault>"
            } else if action.ends_with("#GetSpecificPortMappingEntry\"") {
                if body.contains("<NewExternalPort>62001</NewExternalPort>")
                    || body.contains("<NewExternalPort>54321</NewExternalPort>")
                {
                    "<GetSpecificPortMappingEntryResponse><NewInternalPort>45678</NewInternalPort><NewInternalClient>192.168.1.7</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>Campfire room</NewPortMappingDescription><NewLeaseDuration>120</NewLeaseDuration></GetSpecificPortMappingEntryResponse>"
                } else if body.contains("<NewExternalPort>62002</NewExternalPort>") {
                    "<GetSpecificPortMappingEntryResponse><NewInternalPort>45678</NewInternalPort><NewInternalClient>192.168.1.7</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>Other app</NewPortMappingDescription><NewLeaseDuration>0</NewLeaseDuration></GetSpecificPortMappingEntryResponse>"
                } else {
                    "<Fault><detail><UPnPError><errorCode>714</errorCode><errorDescription>NoSuchEntryInArray</errorDescription></UPnPError></detail></Fault>"
                }
            } else if action.ends_with("#AddPortMapping\"") {
                assert!(body.contains("<NewLeaseDuration>180</NewLeaseDuration>"));
                if body.contains("<NewExternalPort>62003</NewExternalPort>") {
                    "<Fault><detail><UPnPError><errorCode>718</errorCode><errorDescription>ConflictInMappingEntry</errorDescription></UPnPError></detail></Fault>"
                } else if body.contains("<NewExternalPort>62004</NewExternalPort>") {
                    "<Fault><detail><UPnPError><errorCode>606</errorCode><errorDescription>private router text</errorDescription></UPnPError></detail></Fault>"
                } else {
                    assert!(
                        body.contains("<NewExternalPort>62000</NewExternalPort>")
                            || body.contains("<NewExternalPort>62001</NewExternalPort>")
                    );
                    "<AddPortMappingResponse/>"
                }
            } else if action.ends_with("#AddAnyPortMapping\"") {
                assert!(body.contains("<NewProtocol>UDP</NewProtocol>"));
                assert!(body.contains("<NewInternalClient>192.168.1.7</NewInternalClient>"));
                if body.contains("<NewInternalPort>45679</NewInternalPort>") {
                    return Err(RequestError::ErrorCode(725, "private router text".into()));
                }
                if body.contains("<NewInternalPort>45680</NewInternalPort>") {
                    return Err(RequestError::ErrorCode(899, "private router text".into()));
                }
                assert!(body.contains("<NewInternalPort>45678</NewInternalPort>"));
                assert!(body.contains("<NewLeaseDuration>180</NewLeaseDuration>"));
                "<AddAnyPortMappingResponse><NewReservedPort>54321</NewReservedPort></AddAnyPortMappingResponse>"
            } else {
                assert!(action.ends_with("#DeletePortMapping\""));
                assert!(body.contains("<NewProtocol>UDP</NewProtocol>"));
                assert!(body.contains("<NewExternalPort>54321</NewExternalPort>"));
                "<DeletePortMappingResponse/>"
            };
            Ok(format!("<Envelope><Body>{response}</Body></Envelope>"))
        }
    }

    let add_fields = [
        "NewExternalPort",
        "NewProtocol",
        "NewInternalClient",
        "NewInternalPort",
        "NewLeaseDuration",
    ];
    let mut gateway = Gateway {
        addr: "192.168.1.1:5000".parse().unwrap(),
        root_url: "/".into(),
        control_url: "/control".into(),
        control_schema_url: "/schema".into(),
        control_schema: [
            ("AddAnyPortMapping", &add_fields[..]),
            ("AddPortMapping", &add_fields[..]),
            ("GetSpecificPortMappingEntry", &[][..]),
            ("DeletePortMapping", &["NewProtocol", "NewExternalPort"][..]),
        ]
        .into_iter()
        .map(|(action, fields)| {
            (
                action.to_owned(),
                fields.iter().map(ToString::to_string).collect(),
            )
        })
        .collect(),
        service_type: "urn:schemas-upnp-org:service:WANIPConnection:2".into(),
        provider: TestRouter,
    };
    check_temporary_mapping_support(&mut gateway).unwrap();
    let local = "192.168.1.7:45678".parse().unwrap();
    assert_eq!(
        reserve_port(&gateway, local, NonZeroU16::new(62004)).await,
        Err(MappingReason::PortRequest(RequestFailure::NotAuthorized))
    );
    for (port, expected) in [
        (45679, MappingReason::TemporaryLeaseUnsupported),
        (
            45680,
            MappingReason::PortRequest(RequestFailure::RequestRejected(899)),
        ),
    ] {
        assert_eq!(
            reserve_port(&gateway, SocketAddr::new(local.ip(), port), None).await,
            Err(expected)
        );
    }
    let port = reserve_port(&gateway, local, None).await.unwrap();
    assert_eq!(port.get(), 54321);
    release_port(&gateway, local, port.get()).await.unwrap();
    release_port(&gateway, local, 62002).await.unwrap();
    release_port(&gateway, local, 62000).await.unwrap();
    for (preferred, expected) in [
        (62000, 62000),
        (62001, 62001),
        (62002, 54321),
        (62003, 54321),
    ] {
        let port = reserve_port(&gateway, local, NonZeroU16::new(preferred))
            .await
            .unwrap();
        assert_eq!(port.get(), expected);
    }
    let address_denied = gateway.clone();
    gateway
        .control_schema
        .get_mut("AddPortMapping")
        .unwrap()
        .retain(|field| field != "NewLeaseDuration");
    assert_eq!(
        check_temporary_mapping_support(&mut gateway),
        Err(MappingReason::TemporaryLeaseUnsupported)
    );
    assert_eq!(
        select_wan_service(vec![gateway, address_denied])
            .await
            .err(),
        Some(MappingReason::ExternalIp(RequestFailure::NotAuthorized))
    );
    assert_eq!(
        select_wan_service::<TestRouter>(Vec::new()).await.err(),
        Some(MappingReason::NoWanService)
    );
}
