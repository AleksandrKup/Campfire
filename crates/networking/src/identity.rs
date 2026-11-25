//! Authenticated peer identities and signature types used by the adapter.

pub use iroh::{EndpointAddr, EndpointId, PublicKey, SecretKey, Signature, TransportAddr};

pub fn valid_peer_id(value: &str) -> bool {
    value.parse::<EndpointId>().is_ok()
}

pub fn peer_id(key: &[u8; 32]) -> PublicKey {
    SecretKey::from_bytes(key).public()
}
