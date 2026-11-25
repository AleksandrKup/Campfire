use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

pub fn random_id() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 16]>())
}
