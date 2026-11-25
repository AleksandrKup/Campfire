pub(crate) use campfire_domain::chat::identity::MessageKey;

pub(crate) fn valid_message_key(key: &MessageKey) -> bool {
    key.is_valid(campfire_networking::identity::valid_peer_id)
}
