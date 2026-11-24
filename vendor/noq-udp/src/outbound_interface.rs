//! Optional process-wide interface restriction for Campfire transports.
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
#[cfg(windows)]
use std::os::windows::io::AsRawSocket;
use std::{io, num::NonZeroU32, sync::OnceLock};
#[cfg(windows)]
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
#[cfg(windows)]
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

/// Restrict egress and ingress to the selected Linux interface.
#[cfg(target_os = "linux")]
pub fn restrict(socket: &impl AsRawFd, _ipv4: bool, _ipv6: bool) -> io::Result<()> {
    let Some(interface) = OUTBOUND_INTERFACE.get() else {
        return Ok(());
    };
    let index = interface
        .as_ref()
        .map_err(|error| io::Error::other(error.clone()))?
        .get();
    // SO_BINDTOIFINDEX applies to IPv4 and IPv6 on the same socket.
    let result = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_BINDTOIFINDEX,
            (&raw const index).cast(),
            size_of::<u32>() as libc::socklen_t,
        )
    };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
