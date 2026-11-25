pub(crate) use campfire_domain::chat::identity::MessageKey;

pub(crate) fn valid_message_key(key: &MessageKey) -> bool {
    key.is_valid(|author| author.parse::<iroh::EndpointId>().is_ok())
}
