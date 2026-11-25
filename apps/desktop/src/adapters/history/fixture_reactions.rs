mod tests {
    use crate::storage::test_fixture_root;
    use campfire_infrastructure::history::rooms::test_support;

    #[test]
    fn reload_preserves_actor_sets_removals_and_author_scoped_message_ids() {
        test_support::reload_preserves_actor_sets_removals_and_author_scoped_message_ids(
            &test_fixture_root(),
        );
    }

    #[test]
    fn unknown_schema_is_read_only_and_corrupt_tail_does_not_swallow_new_events() {
        test_support::unknown_schema_is_read_only_and_corrupt_tail_does_not_swallow_new_events(
            &test_fixture_root(),
        );
    }

    #[test]
    fn retention_preserves_new_events_unknown_records_and_cancellation() {
        test_support::retention_preserves_new_events_unknown_records_and_cancellation(
            &test_fixture_root(),
        );
    }

    #[test]
    fn invalid_room_does_not_create_a_reaction_directory() {
        test_support::invalid_room_does_not_create_a_reaction_directory(&test_fixture_root());
    }
}
