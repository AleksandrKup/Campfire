use campfire_networking::contact_requests::test_support;

#[test]
fn different_room_keys_cannot_replace_a_request_or_supply_its_shared_token() {
    test_support::different_room_keys_cannot_replace_a_request_or_supply_its_shared_token();
}

#[test]
fn saved_requests_keep_decisions_and_ignore_old_nonces_and_other_rooms() {
    test_support::saved_requests_keep_decisions_and_ignore_old_nonces_and_other_rooms();
}

#[test]
fn retry_never_discloses_a_contact_token_to_a_different_room_key() {
    test_support::retry_never_discloses_a_contact_token_to_a_different_room_key();
}

#[test]
fn cancellation_can_revoke_only_its_unacknowledged_friendship() {
    test_support::cancellation_can_revoke_only_its_unacknowledged_friendship();
}

#[test]
fn simultaneous_requests_choose_the_same_token_and_cancellation_disables_acceptance() {
    test_support::simultaneous_requests_choose_the_same_token_and_cancellation_disables_acceptance(
    );
}
