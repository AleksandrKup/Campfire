use super::reverse_tuple::ReturnPath;
use noq_udp::{EcnCodepoint, Transmit, UdpSocketState};
use std::{
    io::{self, ErrorKind},
    net::{SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DatagramShape {
    pub(super) ecn: Option<EcnCodepoint>,
    pub(super) len: usize,
    pub(super) segment_size: Option<usize>,
}

impl DatagramShape {
    const BASELINE: Self = Self {
        ecn: Some(EcnCodepoint::Ect0),
        len: 1200,
        segment_size: None,
    };

    fn segment_len(self) -> Option<usize> {
        let segment = self.segment_size.unwrap_or(self.len);
        // Bound allocations, datagrams, and the minimum challenge on the wire.
        // A short final segment cannot reliably identify this send.
        let tail = self.len.checked_rem(segment)?;
        if !(16..=65_535).contains(&self.len)
            || self.len.div_ceil(segment) > 64
            || (1..16).contains(&tail)
            || segment < 16
        {
            return None;
        }
        Some(segment.min(self.len))
    }
}

fn receive_segments(
    receiver: &UdpSocket,
    expected: SocketAddr,
    payload: &[u8],
    segment_len: usize,
) -> io::Result<(usize, bool)> {
    let mut received = vec![false; payload.len().div_ceil(segment_len)];
    let deadline = Instant::now() + Duration::from_millis(750);
    // Delayed QUIC datagrams on the reused port may be larger than the challenge.
    let mut buffer = vec![0; 65_535];
    let mut same_source = true;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        receiver.set_read_timeout(Some(remaining))?;
        let (bytes, source) = match receiver.recv_from(&mut buffer) {
            Ok(packet) => packet,
            Err(error) if matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                break;
            }
            Err(error) => return Err(error),
        };
        if let Some(index) = payload
            .chunks(segment_len)
            .position(|chunk| chunk == &buffer[..bytes])
        {
            received[index] = true;
            same_source &= source == expected;
            if received.iter().all(|&seen| seen) {
                break;
            }
        }
    }
    Ok((received.iter().filter(|&&seen| seen).count(), same_source))
}

#[derive(Debug, PartialEq)]
enum SendOutcome {
    Rejected(Option<i32>),
    Accepted {
        received: usize,
        expected: usize,
        source: &'static str,
    },
}

fn observe_send(
    sender: &UdpSocket,
    state: &UdpSocketState,
    receiver: &UdpSocket,
    expected_source: SocketAddr,
    transmit: &Transmit<'_>,
    segment_len: usize,
) -> io::Result<SendOutcome> {
    // The compatibility send() can turn native errors into a successful return.
    if let Err(error) = state.try_send(sender.into(), transmit) {
        return Ok(SendOutcome::Rejected(error.raw_os_error()));
    }
    let (received, same_source) =
        receive_segments(receiver, expected_source, transmit.contents, segment_len)?;
    let source = match (received, same_source) {
        (0, _) => "unobserved",
        (_, true) => "matches",
        (_, false) => "differs",
    };
    Ok(SendOutcome::Accepted {
        received,
        expected: transmit.contents.len().div_ceil(segment_len),
        source,
    })
}

fn compare_shape(
    sender: &UdpSocket,
    state: &UdpSocketState,
    receiver: &UdpSocket,
    path: &ReturnPath,
    label: &str,
    shape: DatagramShape,
) -> io::Result<()> {
    let Some(segment_len) = shape.segment_len() else {
        eprintln!("return strict-udp shape={label} skipped=shape-out-of-probe-bounds");
        return Ok(());
    };
    let explicit_first: bool = rand::random();
    for explicit in [explicit_first, !explicit_first] {
        let mut payload = vec![0u8; shape.len];
        rand::fill(&mut payload[..]);
        let transmit = Transmit {
            destination: path.host,
            src_ip: explicit.then_some(path.guest.ip()),
            ecn: shape.ecn,
            contents: &payload,
            segment_size: shape.segment_size,
        };
        match observe_send(sender, state, receiver, path.guest, &transmit, segment_len)? {
            SendOutcome::Rejected(code) => eprintln!(
                "return strict-udp shape={label} explicit={explicit} send=rejected code={code:?}"
            ),
            SendOutcome::Accepted {
                received,
                expected,
                source,
            } => eprintln!(
                "return strict-udp shape={label} explicit={explicit} send=accepted received={received}/{expected} source={source}"
            ),
        }
    }
    Ok(())
}

pub(super) fn compare(
    path: &ReturnPath,
    failed_shape: Option<DatagramShape>,
) -> Result<(), &'static str> {
    let host = UdpSocket::bind(path.host).map_err(|_| "strict UDP host rebind failed")?;
    let guest =
        UdpSocket::bind(path.guest_binding).map_err(|_| "strict UDP guest rebind failed")?;
    let state =
        UdpSocketState::new((&guest).into()).map_err(|_| "strict UDP socket setup failed")?;
    compare_shape(
        &guest,
        &state,
        &host,
        path,
        "baseline",
        DatagramShape::BASELINE,
    )
    .map_err(|_| "strict UDP baseline receive failed")?;
    if let Some(shape) = failed_shape {
        compare_shape(&guest, &state, &host, path, "exact-error", shape)
            .map_err(|_| "strict UDP error-shape receive failed")?;
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn distinguishes_native_rejection_from_delivery_for_both_source_modes() -> io::Result<()>
{
    use std::net::Ipv4Addr;
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let sender = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let expected = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), sender.local_addr()?.port());
    let state = UdpSocketState::new((&sender).into())?;
    for src_ip in [None, Some(expected.ip())] {
        let challenge = rand::random::<[u8; 32]>();
        let transmit = Transmit {
            destination: receiver.local_addr()?,
            ecn: Some(EcnCodepoint::Ect0),
            contents: &challenge,
            segment_size: None,
            src_ip,
        };
        assert_eq!(
            observe_send(
                &sender,
                &state,
                &receiver,
                expected,
                &transmit,
                challenge.len()
            )?,
            SendOutcome::Accepted {
                received: 1,
                expected: 1,
                source: "matches"
            }
        );
        let oversized = vec![0; 65_508];
        let rejected = Transmit {
            contents: &oversized,
            ..transmit
        };
        assert_eq!(
            observe_send(
                &sender,
                &state,
                &receiver,
                expected,
                &rejected,
                oversized.len()
            )?,
            SendOutcome::Rejected(Some(10040))
        );
    }
    Ok(())
}

pub(crate) fn counts_distinct_returned_segments_and_checks_their_source() -> io::Result<()> {
    use std::net::Ipv4Addr;
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let payload = rand::random::<[u8; 64]>();
    for segment in [&payload[32..], &payload[32..], &payload[..32]] {
        sender.send_to(segment, receiver.local_addr()?)?;
    }
    // All challenges arrive, but from a different port than the expected tuple.
    assert_eq!(
        receive_segments(&receiver, receiver.local_addr()?, &payload, 32)?,
        (2, false)
    );
    Ok(())
}

pub(crate) fn bounds_replay_without_changing_original_segmentation() {
    let mut shape = DatagramShape::BASELINE;
    assert_eq!(shape.segment_len(), Some(1200));
    shape.segment_size = Some(600);
    assert_eq!(shape.segment_len(), Some(600));
    shape.segment_size = Some(1201);
    assert_eq!(shape.segment_len(), Some(1200));
    shape.segment_size = Some(1199);
    assert_eq!(shape.segment_len(), None);
    shape.segment_size = Some(0);
    assert_eq!(shape.segment_len(), None);
    shape.len = usize::MAX;
    assert_eq!(shape.segment_len(), None);
}
