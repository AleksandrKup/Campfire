use sha2::{Digest, Sha256};

/// Display fingerprint of an authenticated public key in the legacy format.
pub fn public_key(key: &[u8; 32]) -> String {
    format!("{:x}", Sha256::digest(key))
}
