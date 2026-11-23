#[cfg(windows)]
use std::num::NonZeroU32;
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    sync::OnceLock,
};

pub(crate) const RELAY_ERROR: &str =
    "Relay недоступен через Wi-Fi. Проверьте подключение и работу Happ.";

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

pub(crate) struct WifiInterface {
    #[cfg(windows)]
    index: NonZeroU32,
    pub(crate) name: String,
    pub(crate) ipv4: Ipv4Addr,
    pub(crate) ipv6: Option<Ipv6Addr>,
}

static WIFI_INTERFACE: OnceLock<Result<WifiInterface, String>> = OnceLock::new();

pub(crate) fn configure() {
    let interface = WIFI_INTERFACE.get_or_init(detect);
    #[cfg(windows)]
    noq_udp::outbound_interface::configure(
        interface
            .as_ref()
            .map(|wifi| noq_udp::outbound_interface::Interface {
                index: wifi.index,
                ipv4: wifi.ipv4,
                ipv6: wifi.ipv6,
            })
            .map_err(Clone::clone),
    );
    #[cfg(not(windows))]
    let _ = interface;
}

pub(crate) fn active() -> Result<Option<&'static WifiInterface>, &'static str> {
    WIFI_INTERFACE
        .get()
        .map(|interface| interface.as_ref().map_err(String::as_str))
        .transpose()
}

pub(crate) fn enabled() -> bool {
    WIFI_INTERFACE.get().is_some()
}

#[cfg(not(windows))]
fn detect() -> Result<WifiInterface, String> {
    Err("Обход Happ доступен только в Windows.".into())
}

#[cfg(windows)]
fn detect() -> Result<WifiInterface, String> {
    use std::{ffi::c_void, ptr};
    use windows::Win32::{
        NetworkManagement::{
            IpHelper::{FreeMibTable, GetIfTable2, GetUnicastIpAddressTable, IF_TYPE_IEEE80211},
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
        .map_err(|error| format!("Не удалось прочитать IP-адреса Wi-Fi: {error}"))?;
    let _addresses = Table(addresses.cast());
    // Both IP Helper tables contain a variable number of entries after the header.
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
    for interface in interfaces.iter().filter(
        |row: &&windows::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2| {
            row.Type == IF_TYPE_IEEE80211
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
            let end = interface
                .Alias
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(interface.Alias.len());
            return Ok(WifiInterface {
                index,
                name: String::from_utf16_lossy(&interface.Alias[..end]),
                ipv4,
                ipv6,
            });
        }
    }
    Err("QUIC и relay недоступны: нет активного физического Wi-Fi с IPv4. Подключите Wi-Fi и перезапустите Campfire.".into())
}

#[cfg(all(test, windows))]
#[tokio::test]
#[ignore = "Sets a process-wide invalid Wi-Fi policy; run this test alone"]
async fn unavailable_wifi_blocks_quic_and_relay() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use iroh::{Endpoint, SecretKey, endpoint::presets};
    use std::{net::UdpSocket, path::Path, time::Duration};

    const ERROR: &str = "QUIC и relay недоступны: тестовый отказ адаптера Wi-Fi.";
    WIFI_INTERFACE
        .set(Err(ERROR.into()))
        .ok()
        .context("Policy already set")?;
    configure();
    let binding = super::binding::bind_profile_endpoint(
        Path::new("."),
        SecretKey::generate(),
        b"campfire/wifi-unavailable-test",
        super::mode::EndpointMode::Internet,
        super::binding::ServiceKind::Contacts,
    )
    .await;
    ensure!(
        binding
            .err()
            .context("Campfire started with no Wi-Fi")?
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
        "Relay used the default Windows route with Wi-Fi unavailable"
    );
    Ok(())
}
