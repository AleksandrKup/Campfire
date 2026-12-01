pub(crate) mod send_errors;
use send_errors::SendErrors;

use super::{RoomHandle, fixture_snapshot, strict_udp::DatagramShape};
use crate::room::fixture_activity::{SocketActivity, handshakes::Pair};
use iroh::EndpointAddr;
use std::{
    collections::BTreeMap,
    fmt,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tracing::{
    Event, Metadata, Subscriber,
    field::{Field, Visit},
};
use tracing_subscriber::{
    Layer,
    layer::{Context, SubscriberExt},
};

// iroh 1.4.1 emits this event only after its transport reports a successful
// send. Some sends (including mixed-path Initial packets) take other paths.
#[derive(Default, Clone)]
pub(super) struct TransmitTrace(Arc<Mutex<Option<Round>>>);

pub(super) struct Measurement {
    pub(super) route: Result<super::reverse_tuple::ReturnPath, &'static str>,
    pub(super) coverage: Result<(), &'static str>,
    pub(super) exact_error_shape: Option<DatagramShape>,
}

struct Round {
    runtime: tokio::runtime::Id,
    baseline: SocketActivity,
    paths: BTreeMap<Path, u64>,
    unclassified_bytes: u64,
    send_errors: SendErrors,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Path {
    local: Option<IpAddr>,
    destination: SocketAddr,
}

impl Path {
    fn parse(value: &str) -> Option<Self> {
        let value = value.strip_prefix("Ip(")?.strip_suffix(')')?;
        let (local, destination) = match value.split_once("->") {
            Some((local, destination)) => (Some(local.parse().ok()?), destination),
            None => (None, value),
        };
        Some(Self {
            local,
            destination: destination.parse().ok()?,
        })
    }
}

#[derive(Default)]
struct Transmit {
    path: Option<Path>,
    bytes: u64,
}

impl Visit for Transmit {
    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "len" {
            self.bytes = value;
        }
    }
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "dst" {
            self.path = Path::parse(&format!("{value:?}"));
        }
    }
}

impl<S: Subscriber> Layer<S> for TransmitTrace {
    fn enabled(&self, meta: &Metadata<'_>, _: Context<'_, S>) -> bool {
        if meta.target() == "noq_udp" {
            return meta.is_event() && *meta.level() == tracing::Level::DEBUG;
        }
        meta.is_event()
            && meta.target() == "iroh::socket::transports"
            && ["dst", "len", "datagram_count"]
                .iter()
                .all(|name| meta.fields().field(*name).is_some())
    }
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut active = self.0.lock().unwrap();
        let Some(round) = active.as_mut().filter(|r| r.runtime == runtime.id()) else {
            return;
        };
        if event.metadata().target() == "noq_udp" {
            event.record(&mut round.send_errors);
            return;
        }
        let mut transmit = Transmit::default();
        event.record(&mut transmit);
        if let Some(path) = transmit.path
            && (round.paths.len() < 32 || round.paths.contains_key(&path))
        {
            *round.paths.entry(path).or_default() += transmit.bytes;
        } else {
            round.unclassified_bytes += transmit.bytes;
        }
    }
}

impl TransmitTrace {
    pub(super) fn install() -> anyhow::Result<Self> {
        let trace = Self::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(trace.clone()),
        )?;
        Ok(trace)
    }
    pub(super) fn begin(&self, host: &RoomHandle, guest: &RoomHandle) -> Option<Arc<Pair>> {
        let host = fixture_snapshot(host, Duration::from_millis(500)).ok()?;
        let guest = fixture_snapshot(guest, Duration::from_millis(500)).ok()?;
        let pair = Pair::begin(host.runtime_id, guest.runtime_id);
        *self.0.lock().unwrap() = Some(Round {
            runtime: guest.runtime_id,
            baseline: guest.socket,
            paths: BTreeMap::new(),
            unclassified_bytes: 0,
            send_errors: SendErrors::default(),
        });
        Some(pair)
    }
    pub(super) fn report(
        &self,
        host_room: &RoomHandle,
        guest: &RoomHandle,
        host: &EndpointAddr,
    ) -> Measurement {
        let snapshot = fixture_snapshot(guest, Duration::from_millis(500));
        let round = self.0.lock().unwrap().take();
        let route = snapshot
            .as_ref()
            .map_err(|&reason| reason)
            .and_then(|guest| super::reverse_tuple::observed(host_room, guest, host));
        let (Ok(guest), Some(round)) = (snapshot, round) else {
            eprintln!("return transmit snapshot unavailable");
            return Measurement {
                route,
                coverage: Err("Guest snapshots unavailable for transmit measurement"),
                exact_error_shape: None,
            };
        };
        let sent = guest.socket.since(round.baseline);
        let peer = guest.last_incoming.as_ref().and_then(|s| s.peer);
        let local = guest.last_incoming.as_ref().and_then(|s| s.local);
        let exact_error_shape = round.send_errors.report(peer, local, host);
        let mut exact_bytes = 0;
        let mut other_hint_bytes = 0;
        let mut outside_hints_bytes = 0;
        let mut local_matches = 0;
        let mut local_differs = 0;
        for (path, bytes) in round.paths {
            if Some(path.destination) == peer {
                exact_bytes += bytes;
                if let (Some(requested), Some(observed)) = (path.local, local) {
                    if requested == observed {
                        local_matches += bytes;
                    } else {
                        local_differs += bytes;
                    }
                }
            } else if host.ip_addrs().any(|hint| *hint == path.destination) {
                other_hint_bytes += bytes;
            } else {
                outside_hints_bytes += bytes;
            }
        }
        eprintln!(
            "return transmit has_incoming_peer={} socket_sent_v4={} socket_sent_v6={} exact_bytes={exact_bytes} other_hint_bytes={other_hint_bytes} outside_hints_bytes={outside_hints_bytes} unclassified_bytes={} exact_requested_local_matches={local_matches} exact_requested_local_differs={local_differs} udp_error_reports={} last_udp_error_code={:?}",
            peer.is_some(),
            sent.sent_v4,
            sent.sent_v6,
            round.unclassified_bytes,
            round.send_errors.reports,
            round.send_errors.last_code
        );
        let coverage = (exact_bytes + other_hint_bytes + outside_hints_bytes > 0)
            .then_some(())
            .ok_or("No classified direct sends in the guest runtime");
        Measurement {
            route,
            coverage,
            exact_error_shape,
        }
    }
}

pub(crate) fn reads_direct_paths_with_and_without_a_requested_source() {
    let remote: SocketAddr = "[::1]:7350".parse().unwrap();
    assert_eq!(
        Path::parse("Ip(::1->[::1]:7350)"),
        Some(Path {
            destination: remote,
            local: Some(remote.ip()),
        })
    );
    assert_eq!(Path::parse("Ip(127.0.0.1:7350)").unwrap().local, None);
    assert!(Path::parse("Custom(unknown)").is_none());
    assert!(Path::parse("Ip(?->127.0.0.1:7350)").is_none());
}

#[cfg(windows)]
pub(crate) fn windows_udp_send_can_report_success_after_a_socket_error() -> anyhow::Result<()> {
    use std::net::{Ipv4Addr, UdpSocket};

    // A single datagram above the IPv4 UDP payload limit cannot reach even
    // this locally bound receiver. Compare both APIs on the same native socket.
    let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    let socket = noq_udp::UdpSocketState::new((&sender).into())?;
    let payload = vec![0; 65_508];
    let transmit = noq_udp::Transmit {
        destination: receiver.local_addr()?,
        ecn: None,
        contents: &payload,
        segment_size: None,
        src_ip: None,
    };
    let error = socket.try_send((&sender).into(), &transmit).unwrap_err();
    // Windows WSAEMSGSIZE. An unrelated transient socket error is not this control.
    assert_eq!(error.raw_os_error(), Some(10040));

    #[derive(Clone, Default)]
    struct ErrorObserver(Arc<Mutex<SendErrors>>);
    impl<S: Subscriber> Layer<S> for ErrorObserver {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            if event.metadata().target() == "noq_udp" {
                event.record(&mut *self.0.lock().unwrap());
            }
        }
    }
    let observed = ErrorObserver::default();
    tracing::subscriber::with_default(
        tracing_subscriber::registry().with(observed.clone()),
        || {
            // netwatch 0.19.3 calls this compatibility method in UdpSender::poll_send.
            #[allow(deprecated)]
            socket.send((&sender).into(), &transmit)
        },
    )?;
    let observed = observed.0.lock().unwrap();
    observed.check_native_control(receiver.local_addr()?);
    Ok(())
}
