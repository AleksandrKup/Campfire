#[cfg(windows)]
use std::num::NonZeroU32;
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    sync::OnceLock,
};

pub(crate) const RELAY_ERROR: &str =
    "Relay недоступен через выбранный адаптер. Проверьте подключение.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct TransportStatus {
    pub(crate) public_quic: Option<bool>,
    pub(crate) relay_connected: bool,
}

impl TransportStatus {
    pub(crate) fn check(endpoint: &iroh::Endpoint) -> Self {
        use iroh::Watcher as _;
        Self {
            public_quic: endpoint.net_report().get().map(|report| report.has_udp()),
            relay_connected: endpoint
                .home_relay_status()
                .get()
                .iter()
                .any(iroh::endpoint::RelayStatus::is_connected),
        }
    }
}

pub(crate) struct PhysicalInterface {
    #[cfg(windows)]
    index: NonZeroU32,
    pub(crate) name: String,
    pub(crate) ipv4: Ipv4Addr,
    pub(crate) ipv6: Option<Ipv6Addr>,
}

static PHYSICAL_INTERFACE: OnceLock<Result<PhysicalInterface, String>> = OnceLock::new();

pub(crate) fn configure() {
    let interface = PHYSICAL_INTERFACE.get_or_init(detect);
    #[cfg(windows)]
    noq_udp::outbound_interface::configure(
        interface
            .as_ref()
            .map(|adapter| noq_udp::outbound_interface::Interface {
                index: adapter.index,
                ipv4: adapter.ipv4,
                ipv6: adapter.ipv6,
            })
            .map_err(Clone::clone),
    );
    #[cfg(not(windows))]
    let _ = interface;
}

pub(crate) fn active() -> Result<Option<&'static PhysicalInterface>, &'static str> {
    PHYSICAL_INTERFACE
        .get()
        .map(|interface| interface.as_ref().map_err(String::as_str))
        .transpose()
}

pub(crate) fn enabled() -> bool {
    PHYSICAL_INTERFACE.get().is_some()
}

#[cfg(not(windows))]
fn detect() -> Result<PhysicalInterface, String> {
    Err("Обход Happ доступен только в Windows.".into())
}

#[cfg(all(test, windows))]
#[test]
fn saved_wifi_bypass_setting_enables_physical_adapter_selection() -> anyhow::Result<()> {
    // Old releases serialized this key in the portable settings file.
    let settings: crate::app::Settings = serde_json::from_str(r#"{"bypass_happ_over_wifi":true}"#)?;
    let serialized = serde_json::to_value(settings)?;
    assert_eq!(serialized["bypass_happ"], true);
    Ok(())
}

#[cfg(windows)]
fn detect() -> Result<PhysicalInterface, String> {
    use std::{ffi::c_void, ptr};
    use windows::Win32::{
        NetworkManagement::{
            IpHelper::{
                FreeMibTable, GetIfTable2, GetIpForwardTable2, GetIpInterfaceEntry,
                GetUnicastIpAddressTable, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
                MIB_IPFORWARD_ROW2, MIB_IPINTERFACE_ROW,
            },
            Ndis::IfOperStatusUp,
        },
        Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, IpDadStatePreferred},
    };

    struct Table(*mut c_void);
    impl Drop for Table {
        fn drop(&mut self) {
            unsafe { FreeMibTable(self.0) };
        }
    }

    let mut interfaces = ptr::null_mut();
    unsafe { GetIfTable2(&mut interfaces) }
        .ok()
        .map_err(|error| format!("Не удалось прочитать сетевые адаптеры: {error}"))?;
    let _interfaces = Table(interfaces.cast());
    let mut addresses = ptr::null_mut();
    unsafe { GetUnicastIpAddressTable(AF_UNSPEC, &mut addresses) }
        .ok()
        .map_err(|error| format!("Не удалось прочитать IP-адреса адаптеров: {error}"))?;
    let _addresses = Table(addresses.cast());
    let mut routes = ptr::null_mut();
    unsafe { GetIpForwardTable2(AF_INET, &mut routes) }
        .ok()
        .map_err(|error| format!("Не удалось прочитать маршруты IPv4: {error}"))?;
    let _routes = Table(routes.cast());
    // IP Helper tables contain a variable number of entries after the header.
    let routes: &[MIB_IPFORWARD_ROW2] = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*routes).Table).cast::<_>(),
            (*routes).NumEntries as usize,
        )
    };
    let interfaces = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*interfaces).Table).cast::<_>(),
            (*interfaces).NumEntries as usize,
        )
    };
    let addresses = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*addresses).Table).cast::<_>(),
            (*addresses).NumEntries as usize,
        )
    };
    // The first bit in MIB_IF_ROW2_INTERFACE_AND_OPER_STATUS_FLAGS is HardwareInterface.
    const HARDWARE_INTERFACE: u8 = 1;
    let mut selected = None;
    for interface in interfaces.iter().filter(
        |row: &&windows::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2| {
            matches!(row.Type, IF_TYPE_IEEE80211 | IF_TYPE_ETHERNET_CSMACD)
                && row.OperStatus == IfOperStatusUp
                && row.InterfaceAndOperStatusFlags._bitfield & HARDWARE_INTERFACE != 0
        },
    ) {
        let Some(index) = NonZeroU32::new(interface.InterfaceIndex) else {
            continue;
        };
        let mut ipv4 = None;
        let mut ipv6 = None;
        for address in addresses.iter().filter(
            |row: &&windows::Win32::NetworkManagement::IpHelper::MIB_UNICASTIPADDRESS_ROW| {
                row.InterfaceIndex == index.get()
                    && !row.SkipAsSource
                    && row.DadState == IpDadStatePreferred
            },
        ) {
            // The address family determines which member of the Winsock union is valid.
            match unsafe { address.Address.si_family } {
                AF_INET => {
                    let ip = Ipv4Addr::from(
                        unsafe { address.Address.Ipv4.sin_addr.S_un.S_addr }.to_ne_bytes(),
                    );
                    if !ip.is_link_local() {
                        ipv4.get_or_insert(ip);
                    }
                }
                AF_INET6 => {
                    let ip = Ipv6Addr::from(unsafe { address.Address.Ipv6.sin6_addr.u.Byte });
                    if !ip.is_unicast_link_local() {
                        ipv6.get_or_insert(ip);
                    }
                }
                _ => {}
            }
        }
        if let Some(ipv4) = ipv4 {
            let mut ip_interface = MIB_IPINTERFACE_ROW {
                Family: AF_INET,
                InterfaceIndex: index.get(),
                ..Default::default()
            };
            if unsafe { GetIpInterfaceEntry(&mut ip_interface) }.is_err() {
                continue;
            }
            let default_metric = routes
                .iter()
                .filter(|route| {
                    route.InterfaceIndex == index.get()
                        && route.DestinationPrefix.PrefixLength == 0
                        && route.ValidLifetime != 0
                        && !route.Loopback
                })
                .map(|route| u64::from(route.Metric) + u64::from(ip_interface.Metric))
                .min();
            // Keep local-only adapters eligible for direct LAN connections.
            // Among default routes, Windows orders by route plus interface metric.
            let rank = (
                default_metric.is_none(),
                default_metric.unwrap_or(u64::from(ip_interface.Metric)),
                interface.Type != IF_TYPE_ETHERNET_CSMACD,
                index.get(),
            );
            if selected
                .as_ref()
                .is_some_and(|(best_rank, _)| *best_rank <= rank)
            {
                continue;
            }
            let end = interface
                .Alias
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(interface.Alias.len());
            selected = Some((
                rank,
                PhysicalInterface {
                    index,
                    name: String::from_utf16_lossy(&interface.Alias[..end]),
                    ipv4,
                    ipv6,
                },
            ));
        }
    }
    selected.map(|(_, adapter)| adapter).ok_or_else(|| {
        "QUIC и relay недоступны: нет активного физического адаптера Wi-Fi или Ethernet с IPv4. Подключите сеть и перезапустите Campfire.".into()
    })
}

#[cfg(all(test, windows))]
#[tokio::test]
#[ignore = "Sets a process-wide invalid physical adapter policy; run this test alone"]
async fn unavailable_physical_adapter_blocks_quic_and_relay() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use iroh::{Endpoint, SecretKey, endpoint::presets};
    use std::{net::UdpSocket, path::Path, time::Duration};

    const ERROR: &str = "QUIC и relay недоступны: тестовый отказ физического адаптера.";
    PHYSICAL_INTERFACE
        .set(Err(ERROR.into()))
        .ok()
        .context("Policy already set")?;
    configure();
    let binding = super::binding::bind_profile_endpoint(
        Path::new("."),
        SecretKey::generate(),
        b"campfire/adapter-unavailable-test",
        super::mode::EndpointMode::Internet,
        super::binding::ServiceKind::Contacts,
    )
    .await;
    ensure!(
        binding
            .err()
            .context("Campfire started without a physical adapter")?
            .to_string()
            .contains(ERROR)
    );
    let ordinary_udp = UdpSocket::bind("127.0.0.1:0")?;
    ensure!(noq_udp::UdpSocketState::new((&ordinary_udp).into()).is_err());
    ensure!(noq_udp::outbound_interface::source_address(true).is_err());

    // Verify that the actual relay client cannot connect even when the endpoint
    // has no direct sockets and would otherwise use the default Windows route.
    let relay_only = Endpoint::builder(presets::N0)
        .clear_address_lookup()
        .clear_ip_transports()
        .bind()
        .await?;
    let relay_blocked = tokio::time::timeout(Duration::from_secs(8), relay_only.online())
        .await
        .is_err();
    relay_only.close().await;
    ensure!(
        relay_blocked,
        "Relay used the default Windows route with the physical adapter unavailable"
    );
    Ok(())
}
