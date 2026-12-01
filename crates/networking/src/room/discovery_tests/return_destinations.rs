use iroh::EndpointAddr;
use std::{
    fmt,
    io::ErrorKind,
    net::{SocketAddr, UdpSocket},
};

/// The socket is bound before the new guest starts. Only counts leave this fixture.
pub(super) struct ObsoleteDestination<'a> {
    obsolete: &'a UdpSocket,
    advertised_host: &'a EndpointAddr,
    host_matches_advertised: Option<bool>,
    host_matches_obsolete: Option<bool>,
    guest_sent_v4: Option<u64>,
    guest_datagrams: u64,
    guest_bytes: u64,
    other_datagrams: u64,
}

fn matches_binding(sockets: &[SocketAddr], address: &SocketAddr) -> bool {
    sockets.iter().any(|bound| {
        bound.is_ipv4() == address.is_ipv4()
            && bound.port() == address.port()
            && (bound.ip().is_unspecified() || bound.ip() == address.ip())
    })
}

impl<'a> ObsoleteDestination<'a> {
    pub(super) fn new(obsolete: &'a UdpSocket, advertised_host: &'a EndpointAddr) -> Self {
        obsolete.set_nonblocking(true).unwrap();
        Self {
            obsolete,
            advertised_host,
            host_matches_advertised: None,
            host_matches_obsolete: None,
            guest_sent_v4: None,
            guest_datagrams: 0,
            guest_bytes: 0,
            other_datagrams: 0,
        }
    }

    pub(super) fn observe_host(&mut self, bound: &[SocketAddr]) {
        let advertised = self
            .advertised_host
            .ip_addrs()
            .any(|hint| matches_binding(bound, hint));
        let obsolete = matches_binding(bound, &self.obsolete.local_addr().unwrap());
        self.host_matches_advertised = Some(advertised);
        self.host_matches_obsolete = Some(obsolete);
    }

    pub(super) fn observe_guest(&mut self, bound: &[SocketAddr], sent_v4: u64) {
        self.guest_sent_v4 = Some(sent_v4);
        let mut bytes = [0; 65_535];
        // Keep the room's observation deadline bounded even if other datagrams arrive.
        for _ in 0..256 {
            match self.obsolete.recv_from(&mut bytes) {
                Ok((length, source)) if matches_binding(bound, &source) => {
                    self.guest_datagrams += 1;
                    self.guest_bytes += length as u64;
                }
                Ok(_) => self.other_datagrams += 1,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => panic!(
                    "Reading the obsolete fixture destination: {:?}",
                    error.kind()
                ),
            }
        }
    }

    pub(super) fn silent_guest_verified(&self) -> bool {
        self.guest_sent_v4.is_some() && self.guest_datagrams == 0 && self.other_datagrams == 0
    }

    pub(super) fn missing_snapshot(&mut self, index: usize) {
        if index == 0 {
            self.host_matches_advertised = None;
            self.host_matches_obsolete = None;
        } else {
            self.guest_sent_v4 = None;
        }
    }
}

impl fmt::Display for ObsoleteDestination<'_> {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            output,
            "host_bound_matches_advertised={:?}, host_bound_matches_obsolete={:?}, guest_sent_v4_since_restart={:?}, obsolete_guest_datagrams={}, obsolete_guest_bytes={}, obsolete_other_datagrams={}",
            self.host_matches_advertised,
            self.host_matches_obsolete,
            self.guest_sent_v4,
            self.guest_datagrams,
            self.guest_bytes,
            self.other_datagrams
        )
    }
}

pub(crate) fn obsolete_destination_counts_only_the_bound_guests_datagrams() {
    let bind = || UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let (obsolete, live, guest, other) = (bind(), bind(), bind(), bind());
    let address = EndpointAddr::new(iroh::SecretKey::generate().public())
        .with_ip_addr(live.local_addr().unwrap());
    let mut probe = ObsoleteDestination::new(&obsolete, &address);
    let wildcard =
        |socket: &UdpSocket| SocketAddr::from(([0, 0, 0, 0], socket.local_addr().unwrap().port()));
    probe.observe_host(&[wildcard(&live)]);
    assert_eq!(probe.host_matches_advertised, Some(true));
    assert_eq!(probe.host_matches_obsolete, Some(false));
    let stale = obsolete.local_addr().unwrap();
    guest.send_to(b"old", stale).unwrap();
    other.send_to(b"unrelated", stale).unwrap();
    guest.send_to(b"live", live.local_addr().unwrap()).unwrap();
    live.set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    assert_eq!(
        live.recv_from(&mut [0; 64]).unwrap(),
        (4, guest.local_addr().unwrap())
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    loop {
        probe.observe_guest(&[wildcard(&guest)], 7);
        if probe.guest_datagrams == 1 && probe.other_datagrams == 1 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Missing calibration datagram"
        );
        std::thread::yield_now();
    }
    assert_eq!(probe.guest_bytes, 3);
    assert_eq!(probe.guest_sent_v4, Some(7));
}
