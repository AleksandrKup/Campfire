use campfire_application::network_settings::binding::AdapterFailure;
#[cfg(any(windows, target_os = "linux"))]
use std::num::NonZeroU32;
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    sync::OnceLock,
};

pub(crate) struct PhysicalInterface {
    #[cfg(any(windows, target_os = "linux"))]
    pub(super) index: NonZeroU32,
    pub(crate) name: String,
    pub(crate) ipv4: Ipv4Addr,
    pub(crate) ipv6: Option<Ipv6Addr>,
}

static PHYSICAL_INTERFACE: OnceLock<Result<PhysicalInterface, AdapterFailure>> = OnceLock::new();

pub fn configure(selected: Option<&AdapterChoice>) {
    let interface = PHYSICAL_INTERFACE.get_or_init(|| detect(selected));
    #[cfg(any(windows, target_os = "linux"))]
    noq_udp::outbound_interface::configure(
        interface
            .as_ref()
            .map(|adapter| adapter.index)
            .map_err(ToString::to_string),
    );
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = interface;
}

pub(crate) fn active() -> Result<Option<&'static PhysicalInterface>, &'static AdapterFailure> {
    PHYSICAL_INTERFACE.get().map(Result::as_ref).transpose()
}

pub use campfire_application::network_settings::Adapter as AdapterChoice;

#[cfg(not(any(windows, target_os = "linux")))]
pub fn adapters() -> Result<Vec<AdapterChoice>, AdapterFailure> {
    Err(AdapterFailure::UnsupportedPlatform)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn detect(_: Option<&AdapterChoice>) -> Result<PhysicalInterface, AdapterFailure> {
    Err(AdapterFailure::UnsupportedPlatform)
}

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "linux")]
pub use linux::adapters;
#[cfg(target_os = "linux")]
use linux::detect;

#[cfg(windows)]
mod windows_adapters {
    use super::{AdapterChoice, AdapterFailure, PhysicalInterface};
    use std::{
        ffi::c_void,
        net::{Ipv4Addr, Ipv6Addr},
        num::NonZeroU32,
        ptr,
    };
    use windows::Win32::{
        NetworkManagement::{
            IpHelper::{
                FreeMibTable, GetIfTable2, GetUnicastIpAddressTable, IF_TYPE_ETHERNET_CSMACD,
                IF_TYPE_IEEE80211, MIB_IF_ROW2, MIB_UNICASTIPADDRESS_ROW,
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

    struct Adapter {
        choice: AdapterChoice,
        index: NonZeroU32,
        active: bool,
    }

    fn physical_adapters() -> Result<Vec<Adapter>, AdapterFailure> {
        let mut interfaces = ptr::null_mut();
        unsafe { GetIfTable2(&mut interfaces) }
            .ok()
            .map_err(|error| {
                eprintln!("GetIfTable2: {error}");
                AdapterFailure::ReadInterfacesFailed
            })?;
        let _interfaces = Table(interfaces.cast());
        // IP Helper returns a variable-length table with entries following the header.
        let rows: &[MIB_IF_ROW2] = unsafe {
            std::slice::from_raw_parts(
                (&raw const (*interfaces).Table).cast::<_>(),
                (*interfaces).NumEntries as usize,
            )
        };
        // The first bit in MIB_IF_ROW2_INTERFACE_AND_OPER_STATUS_FLAGS is HardwareInterface.
        const HARDWARE_INTERFACE: u8 = 1;
        let mut adapters: Vec<_> = rows
            .iter()
            .filter(|row| {
                matches!(row.Type, IF_TYPE_IEEE80211 | IF_TYPE_ETHERNET_CSMACD)
                    && row.InterfaceAndOperStatusFlags._bitfield & HARDWARE_INTERFACE != 0
            })
            .filter_map(|row| {
                let end = row
                    .Alias
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(row.Alias.len());
                Some(Adapter {
                    choice: AdapterChoice {
                        id: format!("{:?}", row.InterfaceGuid),
                        name: String::from_utf16_lossy(&row.Alias[..end]),
                    },
                    index: NonZeroU32::new(row.InterfaceIndex)?,
                    active: row.OperStatus == IfOperStatusUp,
                })
            })
            .collect();
        adapters.sort_by(|left, right| {
            left.choice
                .name
                .cmp(&right.choice.name)
                .then_with(|| left.choice.id.cmp(&right.choice.id))
        });
        Ok(adapters)
    }

    pub fn adapters() -> Result<Vec<AdapterChoice>, AdapterFailure> {
        Ok(physical_adapters()?
            .into_iter()
            .map(|adapter| adapter.choice)
            .collect())
    }

    pub(super) fn detect(
        selected: Option<&AdapterChoice>,
    ) -> Result<PhysicalInterface, AdapterFailure> {
        let selected = selected.ok_or(AdapterFailure::SelectionRequired)?;
        let unavailable = || AdapterFailure::Unavailable(selected.name.clone());
        let adapter = physical_adapters()?
            .into_iter()
            .find(|adapter| adapter.choice.id == selected.id && adapter.active)
            .ok_or_else(unavailable)?;

        let mut addresses = ptr::null_mut();
        unsafe { GetUnicastIpAddressTable(AF_UNSPEC, &mut addresses) }
            .ok()
            .map_err(|error| {
                eprintln!("GetUnicastIpAddressTable: {error}");
                AdapterFailure::ReadAddressesFailed
            })?;
        let _addresses = Table(addresses.cast());
        let addresses: &[MIB_UNICASTIPADDRESS_ROW] = unsafe {
            std::slice::from_raw_parts(
                (&raw const (*addresses).Table).cast::<_>(),
                (*addresses).NumEntries as usize,
            )
        };
        let mut ipv4 = None;
        let mut ipv6 = None;
        for address in addresses.iter().filter(|row| {
            row.InterfaceIndex == adapter.index.get()
                && !row.SkipAsSource
                && row.DadState == IpDadStatePreferred
        }) {
            // The address family determines the valid member of the Winsock union.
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
        Ok(PhysicalInterface {
            name: adapter.choice.name,
            index: adapter.index,
            ipv4: ipv4.ok_or_else(unavailable)?,
            ipv6,
        })
    }
}

#[cfg(windows)]
pub use windows_adapters::adapters;
#[cfg(windows)]
use windows_adapters::detect;

#[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
pub(crate) fn connected_test_adapter() -> anyhow::Result<AdapterChoice> {
    adapters()
        .map_err(anyhow::Error::msg)?
        .into_iter()
        .find(|choice| detect(Some(choice)).is_ok())
        .ok_or_else(|| anyhow::anyhow!("No physical adapter with an active IPv4 address"))
}

#[cfg(all(feature = "test-support", windows))]
pub(crate) fn old_settings_keep_vpn_bypass_enabled_but_require_manual_choice() -> anyhow::Result<()>
{
    assert_eq!(detect(None).err(), Some(AdapterFailure::SelectionRequired));
    let missing = AdapterChoice {
        id: "missing".into(),
        name: "Missing adapter".into(),
    };
    assert_eq!(
        detect(Some(&missing)).err(),
        Some(AdapterFailure::Unavailable(missing.name))
    );
    Ok(())
}

#[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
pub(crate) async fn unavailable_physical_adapter_blocks_direct_quic() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use iroh::SecretKey;
    use std::net::UdpSocket;

    let missing = AdapterChoice {
        id: "missing".into(),
        name: "Тестовый адаптер".into(),
    };
    configure(Some(&missing));
    let binding = super::binding::bind_profile_endpoint(
        &crate::storage::initialize()?.settings,
        SecretKey::generate(),
        b"campfire/adapter-unavailable-test",
        super::mode::EndpointMode::LocalNetwork,
        super::binding::ServiceKind::Contacts,
    )
    .await;
    use campfire_application::network_settings::binding::{
        BindingReason, ProfileBindingFailure, ServiceKind,
    };
    let error = binding
        .err()
        .context("Campfire started without a physical adapter")?;
    assert_eq!(
        crate::errors::cause(&error),
        campfire_application::room::notice::ConnectionCause::Binding(ProfileBindingFailure {
            service: ServiceKind::Contacts,
            reason: BindingReason::Adapter(AdapterFailure::Unavailable(missing.name)),
        })
    );
    let ordinary_udp = UdpSocket::bind("127.0.0.1:0")?;
    ensure!(noq_udp::UdpSocketState::new((&ordinary_udp).into()).is_err());
    Ok(())
}
