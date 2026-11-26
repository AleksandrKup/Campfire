use super::room::PortMappingStatus;
use anyhow::{Context, Result, ensure};
use igd_next::{
    AddPortError, GatewayIpVersion, GetExternalIpError, PortMappingEntry, PortMappingProtocol,
    RequestError, SearchOptions,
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

fn gateway_ipv4(interface: &netdev::Interface) -> Result<Ipv4Addr> {
    interface
        .gateway
        .as_ref()
        .and_then(|gateway| gateway.ipv4.first())
        .copied()
        .context("У адаптера нет шлюза IPv4")
}

fn router_route() -> Result<(Ipv4Addr, Ipv4Addr)> {
    #[cfg(any(windows, target_os = "linux"))]
    if let Some(adapter) = super::vpn_bypass::active().map_err(anyhow::Error::msg)? {
        // Query the selected adapter and ignore the system default VPN route.
        let interface = netdev::get_interfaces()
            .into_iter()
            .find(|interface| interface.index == adapter.index.get())
            .context("Выбранный адаптер недоступен")?;
        return Ok((adapter.ipv4, gateway_ipv4(&interface)?));
    }
    let interface = netdev::get_default_interface().map_err(anyhow::Error::msg)?;
    use netdev::interface::types::InterfaceType;
    ensure!(
        matches!(
            interface.if_type,
            InterfaceType::Ethernet | InterfaceType::Wireless80211
        ),
        "Маршрут по умолчанию не относится к Wi-Fi или Ethernet"
    );
    let source = interface
        .ipv4
        .first()
        .context("У адаптера нет адреса IPv4")?
        .addr();
    Ok((source, gateway_ipv4(&interface)?))
}

async fn discover_router(
    source: Ipv4Addr,
    expected_router: Ipv4Addr,
) -> Result<(Gateway<Tokio>, Ipv4Addr)> {
    let mut options = SearchOptions::default();
    options.bind_addr = (source, 0).into();
    options.gateway_ip_version = GatewayIpVersion::V4;
    options.expected_responder = Some(expected_router.into());
    options.timeout = Some(DISCOVERY_TIMEOUT);
    let gateways = search_gateways(options)
        .await
        .map_err(|error| match error {
            igd_next::SearchError::NoResponseWithinTimeout => {
                anyhow::anyhow!("Роутер не ответил на поиск UPnP")
            }
            _ => anyhow::anyhow!("Не удалось прочитать данные UPnP роутера: {error}"),
        })?;
    select_wan_service(gateways).await
}

async fn select_wan_service<Router: Provider>(
    gateways: Vec<Gateway<Router>>,
) -> Result<(Gateway<Router>, Ipv4Addr)> {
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
        .unwrap_or_else(|| anyhow::anyhow!("Роутер не объявил подходящий WAN-сервис UPnP")))
}

fn check_temporary_mapping_support(gateway: &mut Gateway<impl Provider>) -> Result<()> {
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
    ensure!(
        supports("AddPortMapping", &add_fields)
            && supports("DeletePortMapping", &["NewExternalPort", "NewProtocol"]),
        "UPnP роутера не поддерживает временную аренду с удалением"
    );
    if !supports("AddAnyPortMapping", &add_fields) {
        gateway.control_schema.remove("AddAnyPortMapping");
    }
    Ok(())
}

fn public_ipv4(address: IpAddr) -> Result<Ipv4Addr> {
    let IpAddr::V4(address) = address else {
        anyhow::bail!("Роутер не выдал внешний IPv4");
    };
    let [first, second, ..] = address.octets();
    ensure!(
        first != 0
            && first < 224
            && !address.is_private()
            && !address.is_loopback()
            && !address.is_link_local()
            && !address.is_documentation()
            && !(first == 100 && (64..=127).contains(&second)),
        "Роутер выдал непубличный IPv4. Проверьте CGNAT или второй роутер."
    );
    Ok(address)
}

async fn external_ip(gateway: &Gateway<impl Provider>) -> Result<Ipv4Addr> {
    let address = time::timeout(IO_TIMEOUT, gateway.get_external_ip())
        .await
        .context("Роутер вовремя не ответил на запрос внешнего IP")?
        .map_err(|error| match error {
            GetExternalIpError::ActionNotAuthorized => {
                anyhow::anyhow!("Роутер запретил чтение внешнего IP через UPnP")
            }
            GetExternalIpError::RequestError(RequestError::InvalidResponse(_)) => {
                anyhow::anyhow!("Роутер не вернул корректный внешний IP через UPnP")
            }
            error => anyhow::anyhow!("Не удалось получить внешний IP по UPnP: {error}"),
        })?;
    public_ipv4(address)
}

fn owns_udp_mapping(entry: &PortMappingEntry, local: SocketAddr) -> bool {
    entry.internal_client.parse::<IpAddr>() == Ok(local.ip())
        && entry.internal_port == local.port()
        && entry.port_mapping_description == DESCRIPTION
        && entry.lease_duration > 0
}

async fn reserve_port(
    gateway: &Gateway<impl Provider>,
    local: SocketAddr,
    preferred: Option<NonZeroU16>,
) -> Result<NonZeroU16> {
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
            match time::timeout(
                IO_TIMEOUT,
                gateway.add_port(UDP, port.get(), local, LEASE_SECONDS, DESCRIPTION),
            )
            .await?
            {
                Ok(()) => return Ok(port),
                Err(AddPortError::PortInUse | AddPortError::SamePortValuesRequired) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    // A zero lease is permanent. Never retry with one.
    let port = time::timeout(
        IO_TIMEOUT,
        gateway.add_any_port(UDP, local, LEASE_SECONDS, DESCRIPTION),
    )
    .await??;
    NonZeroU16::new(port).context("Роутер вернул нулевой UDP-порт")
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
        Ok::<_, anyhow::Error>((gateway, local, ip))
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
            eprintln!("Не удалось сохранить внешний UDP-порт Campfire: {error}");
        }
        Ok::<_, anyhow::Error>((gateway, local, SocketAddrV4::new(ip, external_port.get())))
    }
    .await;
    let (gateway, local, mut address) = match result {
        Ok(result) => result,
        Err(error) => {
            let _ = status.send(PortMappingStatus::Unavailable(error.to_string()));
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
            time::timeout(
                IO_TIMEOUT,
                gateway.add_port(
                    UDP,
                    address.port(),
                    local.into(),
                    LEASE_SECONDS,
                    DESCRIPTION,
                ),
            )
            .await??;
            Ok::<_, anyhow::Error>(SocketAddrV4::new(ip, address.port()))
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
    if let Some(error) = renewal_error {
        let _ = status.send(PortMappingStatus::Unavailable(format!(
            "Не удалось продлить временный порт: {error}"
        )));
    }
    let _ = release_port(&gateway, local.into(), address.port()).await;
}

#[cfg(test)]
#[test]
fn rejects_shared_private_and_special_router_addresses() {
    for address in [
        "100.64.0.1",
        "100.127.255.254",
        "192.168.1.1",
        "10.0.0.1",
        "127.0.0.1",
        "224.0.0.1",
        "0.0.0.0",
    ] {
        assert!(public_ipv4(address.parse().unwrap()).is_err(), "{address}");
    }
    assert!(public_ipv4("93.184.215.14".parse().unwrap()).is_ok());
}

#[cfg(all(test, any(windows, target_os = "linux")))]
#[tokio::test]
#[ignore = "Queries the physical router over UPnP without creating any mappings"]
async fn selected_physical_adapter_discovers_upnp_gateway() -> Result<()> {
    let adapter = super::vpn_bypass::connected_test_adapter()?;
    super::vpn_bypass::configure(Some(&adapter));
    let (source, router) = router_route()?;
    let (gateway, _) = discover_router(source, router).await?;
    assert_eq!(gateway.addr.ip(), IpAddr::V4(router));
    Ok(())
}

#[cfg(all(test, any(windows, target_os = "linux")))]
#[tokio::test]
#[ignore = "Creates and removes a temporary mapping for an isolated UDP socket on the physical router"]
async fn physical_router_reuses_a_temporary_port_after_release() -> Result<()> {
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

#[cfg(all(test, any(windows, target_os = "linux")))]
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

#[cfg(test)]
#[tokio::test]
async fn selects_another_wan_service_after_an_empty_external_address() -> Result<()> {
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::{TcpListener, UdpSocket},
    };

    let http = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let ssdp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let broadcast_address = ssdp.local_addr()?;
    let http_address = http.local_addr()?;
    let responder = tokio::spawn(async move {
        let (_, client) = ssdp.recv_from(&mut [0; 1024]).await?;
        let reply = format!("HTTP/1.1 200 OK\r\nLOCATION: http://{http_address}/root.xml\r\n\r\n");
        ssdp.send_to(reply.as_bytes(), client).await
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
        for _ in 0..6 {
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
        let mut options = SearchOptions::default();
        options.bind_addr = (Ipv4Addr::LOCALHOST, 0).into();
        options.broadcast_address = broadcast_address;
        options.expected_responder = Some(Ipv4Addr::LOCALHOST.into());
        options.allowed_gateway_ips.push(Ipv4Addr::LOCALHOST.into());
        let gateways = search_gateways(options).await?;
        assert_eq!(gateways.len(), 2);
        assert_eq!(
            external_ip(&gateways[0]).await.unwrap_err().to_string(),
            "Роутер не вернул корректный внешний IP через UPnP"
        );
        let (gateway, ip) = select_wan_service(gateways).await?;
        assert!(gateway.service_type.contains("WANPPPConnection"));
        assert_eq!(ip, Ipv4Addr::new(93, 184, 215, 14));
        responder.await??;
        server.await??;
        Ok::<_, anyhow::Error>(())
    };
    time::timeout(Duration::from_secs(10), verify).await?
}

#[cfg(test)]
#[tokio::test]
async fn requests_a_temporary_udp_lease_and_releases_the_granted_port() {
    struct TestRouter;

    impl Provider for TestRouter {
        async fn send_async(
            url: &str,
            action: &str,
            body: &str,
        ) -> Result<String, igd_next::RequestError> {
            assert_eq!(url, "http://192.168.1.1:5000/control");
            let response = if action.ends_with("#GetSpecificPortMappingEntry\"") {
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
    gateway
        .control_schema
        .get_mut("AddPortMapping")
        .unwrap()
        .retain(|field| field != "NewLeaseDuration");
    assert!(check_temporary_mapping_support(&mut gateway).is_err());
}
