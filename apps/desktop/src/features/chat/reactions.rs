use campfire_session::chat::reactions::test_support;

#[test]
fn duplicate_delivery_and_removal_never_increment_or_remove_another_actor() {
    test_support::duplicate_delivery_and_removal_never_increment_or_remove_another_actor()
}

#[test]
fn invalid_keys_and_unknown_payload_fields_are_rejected() {
    test_support::invalid_keys_and_unknown_payload_fields_are_rejected()
}

#[test]
#[cfg(windows)]
fn locked_journal_rolls_back_and_an_identical_removal_retry_survives_reload() {
    test_support::locked_journal_rolls_back_and_an_identical_removal_retry_survives_reload(
        &crate::storage::initialize().unwrap().chats,
    )
}

#[test]
fn out_of_order_text_applies_only_latest_actor_state_and_expires_missing_targets() {
    test_support::out_of_order_text_applies_only_latest_actor_state_and_expires_missing_targets()
}
