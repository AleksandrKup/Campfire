use super::{AdapterChoice, NonZeroU32, PhysicalInterface};
use netdev::{Interface, interface::types::InterfaceType};
use std::{net::Ipv4Addr, path::Path};

fn physical_adapters() -> impl Iterator<Item = Interface> {
    netdev::get_interfaces().into_iter().filter(|interface| {
        matches!(
            interface.if_type,
            InterfaceType::Ethernet | InterfaceType::Wireless80211
        ) && Path::new("/sys/class/net")
            .join(&interface.name)
            .join("device")
            .exists()
    })
}

fn choice(interface: &Interface) -> AdapterChoice {
    AdapterChoice {
        id: format!("linux:{}", interface.name),
        name: interface.name.clone(),
    }
}

pub(crate) fn adapters() -> Result<Vec<AdapterChoice>, String> {
    let mut adapters: Vec<_> = physical_adapters()
        .map(|interface| choice(&interface))
        .collect();
    adapters.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(adapters)
}

pub(super) fn detect(selected: Option<&AdapterChoice>) -> Result<PhysicalInterface, String> {
    let selected = selected
        .ok_or("Обход VPN включён. Выберите физический адаптер и перезапустите Campfire.")?;
    let unavailable = || {
        format!(
            "Адаптер «{}» недоступен. Подключите его или выберите другой и перезапустите Campfire.",
            selected.name
        )
    };
    let interface = physical_adapters()
        .find(|interface| {
            interface.is_up() && interface.is_running() && choice(interface).id == selected.id
        })
        .ok_or_else(unavailable)?;
    let index = NonZeroU32::new(interface.index).ok_or_else(unavailable)?;
    let ipv4 = interface
        .ipv4
        .iter()
        .map(|network| network.addr())
        .find(|address| usable_ipv4(*address))
        .ok_or_else(unavailable)?;
    let ipv6 = interface
        .ipv6
        .iter()
        .map(|network| network.addr())
        .find(|address| !(address.is_unspecified() || address.is_unicast_link_local()));
    Ok(PhysicalInterface {
        index,
        name: interface.name,
        ipv4,
        ipv6,
    })
}

fn usable_ipv4(address: Ipv4Addr) -> bool {
    !(address.is_unspecified() || address.is_link_local() || address.is_loopback())
}

#[cfg(test)]
#[test]
#[ignore = "Sets a process-wide loopback restriction for the socket test; run this test alone"]
fn linux_quic_and_upnp_sockets_are_bound_in_the_kernel() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use socket2::{Domain, SockRef, Socket, Type};
    use std::net::UdpSocket;

    let loopback = netdev::get_interfaces()
        .into_iter()
        .find(Interface::is_loopback)
        .context("No loopback interface")?;
    let index = NonZeroU32::new(loopback.index).context("Invalid loopback interface index")?;
    noq_udp::outbound_interface::configure(Ok(index));

    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let _state = noq_udp::UdpSocketState::new((&udp).into())?;
    ensure!(SockRef::from(&udp).device()?.as_deref() == Some(loopback.name.as_bytes()));

    let tcp = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    noq_udp::outbound_interface::restrict(&tcp, true, false)?;
    ensure!(tcp.device()?.as_deref() == Some(loopback.name.as_bytes()));
    Ok(())
}
