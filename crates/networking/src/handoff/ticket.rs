use super::{ALPN, Failure};
use crate::{clock::timestamp, room::PortMappingStatus, shared_endpoint::Binding};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use campfire_application::profile::handoff::Invitation;
use iroh::{EndpointAddr, PublicKey, SecretKey, Signature, endpoint::Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use zeroize::Zeroizing;

const PREFIX: &str = "campfire-device:";
const MAX_INVITATION: usize = 2048;
pub(super) const LIFETIME_SECS: u64 = 180;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Destination {
    host: PublicKey,
    device: PublicKey,
    expires_at: u64,
    addresses: Vec<SocketAddr>,
}

// Keep private key bytes out of serde objects, messages and errors. The key
// proves possession of this one invitation without crossing the QUIC stream.
pub(super) struct Ticket {
    target: Destination,
    capability: SecretKey,
}

fn usable(address: &SocketAddr, loopback: bool) -> bool {
    let ip = address.ip().to_canonical();
    address.port() != 0
        && !ip.is_multicast()
        && !ip.is_unspecified()
        && ip.is_loopback() == loopback
        && !matches!(ip, std::net::IpAddr::V4(ip) if ip.is_broadcast())
}

impl Ticket {
    pub(super) fn issue(binding: &Binding, device: PublicKey) -> Result<Self, Failure> {
        let loopback = binding.loopback;
        let mut addresses = Vec::new();
        if let Some(PortMappingStatus::Active { external, .. }) = &*binding.mapping.borrow() {
            let external = SocketAddr::from(*external);
            if usable(&external, loopback) {
                addresses.push(external);
            }
        }
        let direct = binding.endpoint.addr();
        for address in direct
            .ip_addrs()
            .copied()
            .chain(binding.endpoint.bound_sockets())
        {
            if usable(&address, loopback) && !addresses.contains(&address) {
                addresses.push(address);
                if addresses.len() == 8 {
                    break;
                }
            }
        }
        if addresses.is_empty() {
            return Err(Failure::NotReady);
        }
        Ok(Self {
            target: Destination {
                host: binding.endpoint.id(),
                device,
                addresses,
                expires_at: timestamp().saturating_add(LIFETIME_SECS),
            },
            capability: SecretKey::generate(),
        })
    }

    pub(super) fn encode(&self) -> Result<Invitation, Failure> {
        let mut bytes = Zeroizing::new(Vec::new());
        bytes.extend_from_slice(&*Zeroizing::new(self.capability.to_bytes()));
        serde_json::to_writer(&mut *bytes, &self.target).map_err(|_| Failure::NotReady)?;
        let mut value = String::with_capacity(MAX_INVITATION);
        value.push_str(PREFIX);
        URL_SAFE_NO_PAD.encode_string(&bytes, &mut value);
        Ok(Invitation::from_input(value))
    }

    pub(super) fn parse(
        text: &Invitation,
        binding: &Binding,
        device: PublicKey,
    ) -> Result<Self, Failure> {
        let encoded = text
            .expose()
            .trim()
            .strip_prefix(PREFIX)
            .filter(|value| value.len() <= MAX_INVITATION)
            .ok_or(Failure::InvalidInvitation)?;
        let bytes = Zeroizing::new(
            URL_SAFE_NO_PAD
                .decode(encoded)
                .map_err(|_| Failure::InvalidInvitation)?,
        );
        let (key, address) = bytes
            .split_at_checked(32)
            .ok_or(Failure::InvalidInvitation)?;
        let target: Destination =
            serde_json::from_slice(address).map_err(|_| Failure::InvalidInvitation)?;
        if target.host == binding.endpoint.id() || target.device == device {
            return Err(Failure::SameDevice);
        }
        if target.addresses.is_empty()
            || target.addresses.len() > 8
            || !target
                .addresses
                .iter()
                .all(|address| usable(address, binding.loopback))
        {
            return Err(Failure::InvalidInvitation);
        }
        let now = timestamp();
        if target.expires_at <= now || target.expires_at > now.saturating_add(LIFETIME_SECS + 60) {
            return Err(Failure::Expired);
        }
        Ok(Self {
            target,
            capability: SecretKey::from_bytes(
                key.try_into().map_err(|_| Failure::InvalidInvitation)?,
            ),
        })
    }

    pub(super) fn endpoint(&self) -> EndpointAddr {
        EndpointAddr::from_parts(
            self.target.host,
            self.target
                .addresses
                .iter()
                .copied()
                .map(iroh::TransportAddr::Ip),
        )
    }

    pub(super) fn device(&self) -> PublicKey {
        self.target.device
    }

    // Bind both device signatures, the one-use capability and the visual
    // comparison code to this exact TLS handshake, even on a reused connection.
    pub(super) fn proof(
        &self,
        connection: &Connection,
        receiver: PublicKey,
    ) -> Result<Proof, Failure> {
        let mut channel = Zeroizing::new([0u8; 32]);
        connection
            .export_keying_material(&mut *channel, b"EXPORTER-Campfire-Device-1", ALPN)
            .map_err(|_| Failure::Interrupted)?;
        let digest = Sha256::new()
            .chain_update(ALPN)
            .chain_update(*channel)
            .chain_update(self.capability.public().as_bytes())
            .chain_update(self.target.host.as_bytes())
            .chain_update(self.target.device.as_bytes())
            .chain_update(receiver.as_bytes())
            .chain_update(self.target.expires_at.to_be_bytes())
            .finalize();
        Ok(Proof {
            challenge: digest.into(),
            capability: self.capability.public(),
        })
    }

    pub(super) fn sign(&self, proof: &Proof) -> [u8; 64] {
        self.capability.sign(&proof.challenge).to_bytes()
    }
}

pub(super) struct Proof {
    challenge: [u8; 32],
    capability: PublicKey,
}

impl Proof {
    pub(super) fn verify_capability(&self, signature: &[u8; 64]) -> Result<(), Failure> {
        self.verify(self.capability, signature)
    }
    pub(super) fn verify(&self, device: PublicKey, signature: &[u8; 64]) -> Result<(), Failure> {
        device
            .verify(&self.challenge, &Signature::from_bytes(signature))
            .map_err(|_| Failure::Interrupted)
    }
    pub(super) fn sign(&self, device: &SecretKey) -> [u8; 64] {
        device.sign(&self.challenge).to_bytes()
    }
    pub(super) fn code(&self) -> String {
        let digest = Sha256::new()
            .chain_update(b"campfire-device-comparison")
            .chain_update(self.challenge)
            .finalize();
        let number = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
        format!("{:03} {:03}", number / 1000, number % 1000)
    }
}
