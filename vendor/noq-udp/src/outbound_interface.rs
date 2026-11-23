//! Optional process-wide Windows interface restriction for Campfire transports.
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    num::NonZeroU32,
    os::windows::io::AsRawSocket,
    sync::OnceLock,
};
use windows_sys::Win32::Networking::WinSock;

/// Addresses and Winsock index of the selected Windows adapter.
pub struct Interface {
    pub index: NonZeroU32,
    pub ipv4: Ipv4Addr,
    pub ipv6: Option<Ipv6Addr>,
}

static OUTBOUND_INTERFACE: OnceLock<Result<Interface, String>> = OnceLock::new();

/// Set the routing policy before creating any QUIC or relay sockets.
pub fn configure(interface: Result<Interface, String>) {
    let _ = OUTBOUND_INTERFACE.set(interface);
}

/// Return whether a restriction is enabled, including failed configurations.
pub fn enabled() -> bool {
    OUTBOUND_INTERFACE.get().is_some()
}

/// Return the required local address for a relay socket of the given family.
pub fn source_address(is_ipv4: bool) -> io::Result<Option<IpAddr>> {
    let Some(interface) = OUTBOUND_INTERFACE.get() else {
        return Ok(None);
    };
    let interface = interface
        .as_ref()
        .map_err(|error| io::Error::other(error.clone()))?;
    if is_ipv4 {
        Ok(Some(interface.ipv4.into()))
    } else {
        let ipv6 = interface.ipv6.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                "The selected physical adapter has no eligible IPv6 address",
            )
        })?;
        Ok(Some(ipv6.into()))
    }
}

/// Pin a socket's outgoing route before its first send or connection attempt.
pub fn restrict(socket: &impl AsRawSocket, ipv4: bool, ipv6: bool) -> io::Result<()> {
    let Some(interface) = OUTBOUND_INTERFACE.get() else {
        return Ok(());
    };
    let index = interface
        .as_ref()
        .map_err(|error| io::Error::other(error.clone()))?
        .index
        .get();

    for (required, level, option, value) in [
        (
            ipv4,
            WinSock::IPPROTO_IP,
            WinSock::IP_UNICAST_IF,
            index.to_be(),
        ),
        (ipv6, WinSock::IPPROTO_IPV6, WinSock::IPV6_UNICAST_IF, index),
    ] {
        if required {
            // Winsock expects the IPv4 interface index in network byte order.
            let result = unsafe {
                WinSock::setsockopt(
                    socket.as_raw_socket() as _,
                    level,
                    option as i32,
                    (&raw const value).cast(),
                    size_of::<u32>() as i32,
                )
            };
            if result != 0 {
                let error = unsafe { WinSock::WSAGetLastError() };
                return Err(io::Error::from_raw_os_error(error));
            }
        }
    }
    Ok(())
}
