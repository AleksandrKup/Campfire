//! Optional process-wide Windows interface restriction for Campfire transports.
use std::{
    io,
    num::NonZeroU32,
    os::windows::io::AsRawSocket,
    sync::OnceLock,
};
use windows_sys::Win32::Networking::WinSock;

static OUTBOUND_INTERFACE: OnceLock<Result<NonZeroU32, String>> = OnceLock::new();

/// Set the routing policy before creating any QUIC sockets.
pub fn configure(interface: Result<NonZeroU32, String>) {
    let _ = OUTBOUND_INTERFACE.set(interface);
}

/// Return whether a restriction is enabled, including failed configurations.
pub fn enabled() -> bool {
    OUTBOUND_INTERFACE.get().is_some()
}

/// Pin a socket's outgoing route before its first send or connection attempt.
pub fn restrict(socket: &impl AsRawSocket, ipv4: bool, ipv6: bool) -> io::Result<()> {
    let Some(interface) = OUTBOUND_INTERFACE.get() else {
        return Ok(());
    };
    let index = interface
        .as_ref()
        .map_err(|error| io::Error::other(error.clone()))?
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
