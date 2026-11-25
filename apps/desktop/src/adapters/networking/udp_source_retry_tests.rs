use noq_udp::{EcnCodepoint, Transmit, UdpSocketState};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    os::windows::io::AsRawSocket,
    time::Duration,
};
use windows_sys::Win32::Networking::WinSock::{WSAEINVAL, WSAENETDOWN, WSAEWOULDBLOCK};

#[path = "../../../../../vendor/noq-udp/src/windows_source_retry.rs"]
mod source_retry;

use source_retry::{routed_ipv4_source, send_with_ipv4_source_retry};

fn transmit(destination: SocketAddr, source: Ipv4Addr) -> Transmit<'static> {
    Transmit {
        destination,
        src_ip: Some(source.into()),
        ecn: Some(EcnCodepoint::Ect0),
        contents: b"Campfire IPv4 route fixture",
        segment_size: None,
    }
}

#[test]
fn one_retry_keeps_the_datagram_and_propagates_the_second_result() {
    let source = Ipv4Addr::LOCALHOST;
    let datagram = transmit(SocketAddrV4::new(source, 12345).into(), source);
    for second_error in [
        None,
        Some(WSAEWOULDBLOCK),
        Some(WSAENETDOWN),
        Some(WSAEINVAL),
    ] {
        let mut attempts = 0;
        let result = send_with_ipv4_source_retry(
            &datagram,
            |destination| {
                assert_eq!(SocketAddr::V4(destination), datagram.destination);
                Some(source)
            },
            |packet| {
                assert_eq!(packet.destination, datagram.destination);
                assert_eq!(packet.contents, datagram.contents);
                assert_eq!(packet.ecn, datagram.ecn);
                assert_eq!(packet.segment_size, datagram.segment_size);
                attempts += 1;
                if attempts == 1 {
                    assert_eq!(packet.src_ip, datagram.src_ip);
                    Err(io::Error::from_raw_os_error(WSAEINVAL))
                } else {
                    assert_eq!(packet.src_ip, None);
                    second_error.map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code)))
                }
            },
        );
        assert_eq!(attempts, 2);
        assert_eq!(
            result.err().and_then(|error| error.raw_os_error()),
            second_error
        );
    }
}

#[test]
fn no_retry_after_a_success_or_an_ineligible_failure() {
    let source = Ipv4Addr::LOCALHOST;
    let datagram = transmit(SocketAddrV4::new(source, 12345).into(), source);
    for (packet, first_error) in [
        (datagram.clone(), None),
        (datagram.clone(), Some(WSAEWOULDBLOCK)),
        (datagram.clone(), Some(WSAENETDOWN)),
        (
            Transmit {
                src_ip: None,
                ..datagram
            },
            Some(WSAEINVAL),
        ),
        (
            Transmit {
                src_ip: Some(IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)),
                ..datagram
            },
            Some(WSAEINVAL),
        ),
        (
            Transmit {
                destination: "[::1]:12345".parse().unwrap(),
                ..datagram
            },
            Some(WSAEINVAL),
        ),
        (
            Transmit {
                ecn: None,
                ..datagram
            },
            Some(WSAEINVAL),
        ),
        (
            Transmit {
                ecn: Some(EcnCodepoint::Ect1),
                ..datagram
            },
            Some(WSAEINVAL),
        ),
        (
            Transmit {
                segment_size: Some(20),
                ..datagram
            },
            Some(WSAEINVAL),
        ),
    ] {
        let mut attempts = 0;
        let result = send_with_ipv4_source_retry(
            &packet,
            |_| panic!("route lookup for an ineligible send"),
            |_| {
                attempts += 1;
                first_error.map_or(Ok(()), |code| Err(io::Error::from_raw_os_error(code)))
            },
        );
        assert_eq!(attempts, 1);
        assert_eq!(
            result.err().and_then(|error| error.raw_os_error()),
            first_error
        );
    }
}

#[test]
fn no_retry_when_the_route_lookup_fails_or_selects_another_address() {
    let source = Ipv4Addr::LOCALHOST;
    let datagram = transmit(SocketAddrV4::new(source, 12345).into(), source);
    for routed_source in [None, Some(Ipv4Addr::new(127, 0, 0, 2))] {
        let mut attempts = 0;
        let result = send_with_ipv4_source_retry(
            &datagram,
            |_| routed_source,
            |_| {
                attempts += 1;
                Err(io::Error::from_raw_os_error(WSAEINVAL))
            },
        );
        assert_eq!(attempts, 1);
        assert_eq!(result.unwrap_err().raw_os_error(), Some(WSAEINVAL));
    }
}

fn native_retry_on_local_interface(source: Ipv4Addr) -> io::Result<()> {
    let receiver = UdpSocket::bind((source, 0))?;
    receiver.set_read_timeout(Some(Duration::from_secs(2)))?;
    let sender = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let state = UdpSocketState::new((&sender).into())?;
    let sender_port = sender.local_addr()?.port();
    let datagram = transmit(receiver.local_addr()?, source);
    let mut attempts = 0;
    send_with_ipv4_source_retry(
        &datagram,
        |destination| routed_ipv4_source(sender.as_raw_socket(), destination),
        |packet| {
            attempts += 1;
            if attempts == 1 {
                assert_eq!(packet.src_ip, Some(source.into()));
                return Err(io::Error::from_raw_os_error(WSAEINVAL));
            }
            assert_eq!(packet.src_ip, None);
            state.try_send((&sender).into(), packet)
        },
    )?;
    assert_eq!(attempts, 2);
    let mut buffer = [0u8; 128];
    let (length, sender_address) = receiver.recv_from(&mut buffer)?;
    assert_eq!(&buffer[..length], datagram.contents);
    assert_eq!(
        sender_address,
        SocketAddrV4::new(source, sender_port).into()
    );
    let wrong_source = if source.is_loopback() {
        Ipv4Addr::new(127, 0, 0, 2)
    } else {
        Ipv4Addr::LOCALHOST
    };
    let wrong_interface = Transmit {
        src_ip: Some(wrong_source.into()),
        ..datagram
    };
    let mut rejected_attempts = 0;
    let rejected = send_with_ipv4_source_retry(
        &wrong_interface,
        |destination| routed_ipv4_source(sender.as_raw_socket(), destination),
        |_| {
            rejected_attempts += 1;
            Err(io::Error::from_raw_os_error(WSAEINVAL))
        },
    );
    assert_eq!(rejected_attempts, 1);
    assert_eq!(rejected.unwrap_err().raw_os_error(), Some(WSAEINVAL));
    Ok(())
}

#[test]
fn native_loopback_retry_preserves_source_ip_and_port() -> io::Result<()> {
    native_retry_on_local_interface(Ipv4Addr::LOCALHOST)
}

#[test]
#[ignore = "Requires a local non-loopback IPv4 address in CAMPFIRE_N03_FIXTURE_IFACE_IPV4"]
fn native_retry_preserves_each_of_two_local_interface_routes() -> anyhow::Result<()> {
    let source: Ipv4Addr = std::env::var("CAMPFIRE_N03_FIXTURE_IFACE_IPV4")?.parse()?;
    anyhow::ensure!(
        !source.is_loopback() && !source.is_unspecified(),
        "Expected a non-loopback local IPv4 address"
    );
    native_retry_on_local_interface(Ipv4Addr::LOCALHOST)?;
    native_retry_on_local_interface(source)?;
    Ok(())
}
