use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    os::windows::io::RawSocket,
    ptr,
};

use windows_sys::Win32::Networking::WinSock;

use super::{EcnCodepoint, Transmit};

pub(super) fn send_with_ipv4_source_retry(
    transmit: &Transmit<'_>,
    route_source: impl FnOnce(SocketAddrV4) -> Option<Ipv4Addr>,
    mut send: impl FnMut(&Transmit<'_>) -> io::Result<()>,
) -> io::Result<()> {
    let Err(error) = send(transmit) else {
        return Ok(());
    };
    if error.raw_os_error() != Some(WinSock::WSAEINVAL)
        || transmit.ecn != Some(EcnCodepoint::Ect0)
        || transmit.segment_size.is_some()
    {
        return Err(error);
    }
    let (Some(IpAddr::V4(source)), SocketAddr::V4(destination)) =
        (transmit.src_ip, transmit.destination)
    else {
        return Err(error);
    };
    // Keep the original source on multihomed hosts when Winsock rejects IP_PKTINFO.
    if route_source(destination) != Some(source) {
        return Err(error);
    }
    send(&Transmit {
        src_ip: None,
        ..*transmit
    })
}

pub(super) fn routed_ipv4_source(socket: RawSocket, destination: SocketAddrV4) -> Option<Ipv4Addr> {
    let destination = WinSock::SOCKADDR_IN {
        sin_family: WinSock::AF_INET,
        sin_port: destination.port().to_be(),
        sin_addr: WinSock::IN_ADDR {
            S_un: WinSock::IN_ADDR_0 {
                S_addr: u32::from_ne_bytes(destination.ip().octets()),
            },
        },
        sin_zero: [0; 8],
    };
    let mut source = WinSock::SOCKADDR_IN::default();
    let mut returned = 0;
    let address_size = size_of::<WinSock::SOCKADDR_IN>() as u32;
    let result = unsafe {
        WinSock::WSAIoctl(
            socket as usize,
            WinSock::SIO_ROUTING_INTERFACE_QUERY,
            ptr::from_ref(&destination).cast(),
            address_size,
            ptr::from_mut(&mut source).cast(),
            address_size,
            &mut returned,
            ptr::null_mut(),
            None,
        )
    };
    if result == 0 && returned == address_size && source.sin_family == WinSock::AF_INET {
        let address = unsafe { source.sin_addr.S_un.S_addr };
        return Some(Ipv4Addr::from(address.to_ne_bytes()));
    }
    None
}
