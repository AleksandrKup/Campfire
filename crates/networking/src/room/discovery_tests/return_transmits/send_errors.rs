use super::{DatagramShape, Path};
use iroh::EndpointAddr;
use noq_udp::EcnCodepoint;
use std::{
    fmt,
    net::{IpAddr, SocketAddr},
    str::FromStr,
};
use tracing::field::{Field, Visit};

#[derive(Default)]
pub(super) struct SendErrors {
    pub(super) reports: u64,
    pub(super) last_code: Option<i32>,
    samples: Vec<Sample>,
}

struct Sample {
    code: Option<i32>,
    transmit: Option<FailedTransmit>,
}

#[derive(PartialEq, Eq)]
struct FailedTransmit {
    path: Path,
    shape: DatagramShape,
}

fn parse_optional<T: FromStr>(value: &str) -> Option<Option<T>> {
    if value == "None" {
        Some(None)
    } else {
        Some(Some(
            value
                .strip_prefix("Some(")?
                .strip_suffix(')')?
                .parse()
                .ok()?,
        ))
    }
}

impl FailedTransmit {
    // noq-udp 1.4.1 formats these as one field. Only keep typed metadata.
    fn parse(details: &str) -> Option<Self> {
        let (_, transmit) = details.rsplit_once(", Transmit: { destination: ")?;
        let (destination, transmit) = transmit.strip_suffix(" }")?.split_once(", src_ip: ")?;
        let (local, transmit) = transmit.split_once(", ecn: ")?;
        let (ecn, transmit) = transmit.split_once(", len: ")?;
        let (len, segment) = transmit.split_once(", segment_size: ")?;
        let ecn = match ecn {
            "None" => None,
            "Some(Ect0)" => Some(EcnCodepoint::Ect0),
            "Some(Ect1)" => Some(EcnCodepoint::Ect1),
            "Some(Ce)" => Some(EcnCodepoint::Ce),
            _ => return None,
        };
        Some(Self {
            path: Path {
                local: parse_optional(local)?,
                destination: destination.parse().ok()?,
            },
            shape: DatagramShape {
                ecn,
                len: len.parse().ok()?,
                segment_size: parse_optional(segment)?,
            },
        })
    }

    fn destination_class(&self, peer: Option<SocketAddr>, in_hints: bool) -> &'static str {
        match (peer, in_hints) {
            (Some(exact), _) if exact == self.path.destination => "observed-peer",
            (Some(_), true) => "other-host-hint",
            (None, true) => "host-hint-no-observation",
            (_, false) => "outside-host-hints",
        }
    }

    fn source_class(&self, observed: Option<IpAddr>) -> &'static str {
        match (self.path.local, observed) {
            (None, _) => "unspecified",
            (Some(_), None) => "no-observation",
            (Some(requested), Some(actual)) if requested == actual => "matches",
            _ => "differs",
        }
    }
}

impl SendErrors {
    fn record_message(&mut self, message: &str) {
        let Some(details) = message.strip_prefix("sendmsg error: ") else {
            return;
        };
        self.reports += 1;
        self.last_code = details
            .strip_prefix("Os { code: ")
            .and_then(|error| error.split_once(','))
            .and_then(|(code, _)| code.parse().ok());
        if self.samples.len() < 16 {
            self.samples.push(Sample {
                code: self.last_code,
                transmit: FailedTransmit::parse(details),
            });
        }
    }

    pub(super) fn report(
        &self,
        peer: Option<SocketAddr>,
        local: Option<IpAddr>,
        host: &EndpointAddr,
    ) -> Option<DatagramShape> {
        let mut first_exact = None;
        for sample in &self.samples {
            let code = sample.code;
            if let Some(transmit) = &sample.transmit {
                if Some(transmit.path.destination) == peer {
                    first_exact.get_or_insert(transmit.shape);
                }
                let in_hints = host
                    .ip_addrs()
                    .any(|hint| *hint == transmit.path.destination);
                eprintln!(
                    "return udp-error code={code:?} destination={} requested_source={} ecn={:?} len={} segment_size={:?}",
                    transmit.destination_class(peer, in_hints),
                    transmit.source_class(local),
                    transmit.shape.ecn,
                    transmit.shape.len,
                    transmit.shape.segment_size
                );
            } else {
                eprintln!("return udp-error code={code:?} metadata=unparsed");
            }
        }
        let omitted = self.reports - self.samples.len() as u64;
        if omitted > 0 {
            eprintln!("return udp-error omitted={omitted}");
        }
        first_exact
    }

    #[cfg(windows)]
    pub(super) fn check_native_control(&self, receiver: SocketAddr) {
        assert_eq!((self.reports, self.last_code), (1, Some(10040)));
        let transmit = self.samples[0]
            .transmit
            .as_ref()
            .expect("noq-udp transmit format changed");
        assert!(transmit.path.destination == receiver);
        assert_eq!(transmit.path.local, None);
        assert_eq!(
            (
                transmit.shape.ecn,
                transmit.shape.len,
                transmit.shape.segment_size
            ),
            (None, 65_508, None)
        );
    }
}

impl Visit for SendErrors {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.record_message(&format!("{value:?}"));
        }
    }
}

pub(crate) fn classifies_the_failed_transmit_independently_of_success_events() {
    let details = "Os { code: 10022, kind: InvalidInput, message: \"localized, text }\" }, Transmit: { destination: [::1]:7420, src_ip: Some(::1), ecn: Some(Ect0), len: 2400, segment_size: Some(1200) }";
    let transmit = FailedTransmit::parse(details).unwrap();
    let exact = "[::1]:7420".parse::<SocketAddr>().unwrap();
    let other = "[::1]:7421".parse().unwrap();
    assert_eq!(
        transmit.destination_class(Some(exact), true),
        "observed-peer"
    );
    assert_eq!(
        transmit.destination_class(Some(other), true),
        "other-host-hint"
    );
    assert_eq!(
        transmit.destination_class(None, true),
        "host-hint-no-observation"
    );
    assert_eq!(
        transmit.destination_class(Some(other), false),
        "outside-host-hints"
    );
    assert_eq!(transmit.source_class(Some(exact.ip())), "matches");
    assert_eq!(
        transmit.source_class(Some("127.0.0.1".parse().unwrap())),
        "differs"
    );
    assert_eq!(transmit.source_class(None), "no-observation");
    assert_eq!(
        (
            transmit.shape.ecn,
            transmit.shape.len,
            transmit.shape.segment_size
        ),
        (Some(EcnCodepoint::Ect0), 2400, Some(1200))
    );
    assert_eq!(
        FailedTransmit::parse(&details.replace("Some(::1)", "None"))
            .unwrap()
            .source_class(Some(exact.ip())),
        "unspecified"
    );
    assert!(FailedTransmit::parse(&details.replace("Some(::1)", "unknown")).is_none());
    let mut errors = SendErrors::default();
    for _ in 0..20 {
        errors.record_message("sendmsg error: Os { code: 10022, unrecognized metadata");
    }
    assert_eq!(
        (errors.reports, errors.last_code, errors.samples.len()),
        (20, Some(10022), 16)
    );
    assert!(
        errors
            .samples
            .iter()
            .all(|sample| sample.transmit.is_none())
    );
}
