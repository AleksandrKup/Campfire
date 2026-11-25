mod tests {
    use campfire_infrastructure::history::rooms::test_support;

    #[test]
    fn cleanup_keeps_the_open_room_archive_until_it_is_available() {
        test_support::cleanup_keeps_the_open_room_archive_until_it_is_available(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn retention_uses_local_receipt_time_and_preserves_legacy_corrupt_and_oversized_records() {
        test_support::retention_uses_local_receipt_time_and_preserves_legacy_corrupt_and_oversized_records(&crate::storage::test_fixture_root());
    }

    #[test]
    fn concurrent_append_is_preserved_when_the_scanned_file_is_replaced() {
        test_support::concurrent_append_is_preserved_when_the_scanned_file_is_replaced(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn a_large_append_tail_or_another_replacement_prevents_a_stale_commit() {
        test_support::a_large_append_tail_or_another_replacement_prevents_a_stale_commit(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn unknown_receipt_metadata_keeps_a_message_visible_and_ineligible_for_automatic_deletion() {
        test_support::unknown_receipt_metadata_keeps_a_message_visible_and_ineligible_for_automatic_deletion(&crate::storage::test_fixture_root());
    }

    #[test]
    fn cancelled_cleanup_and_off_policy_leave_files_unchanged_and_new_appends_survive_partial_lines()
     {
        test_support::cancelled_cleanup_and_off_policy_leave_files_unchanged_and_new_appends_survive_partial_lines(&crate::storage::test_fixture_root());
    }

    #[test]
    fn a_background_job_updates_only_room_journals_and_never_removes_attachments() {
        test_support::a_background_job_updates_only_room_journals_and_never_removes_attachments(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn cancellation_after_the_final_tail_sync_preserves_the_original_journal() {
        test_support::cancellation_after_the_final_tail_sync_preserves_the_original_journal(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn corrupt_or_newer_policy_does_not_recover_a_destructive_backup_or_modify_configuration() {
        test_support::corrupt_or_newer_policy_does_not_recover_a_destructive_backup_or_modify_configuration(&crate::storage::test_fixture_root());
    }

    #[cfg(windows)]
    #[test]
    fn a_blocked_atomic_replacement_preserves_the_original_and_removes_its_temporary_copy() {
        test_support::a_blocked_atomic_replacement_preserves_the_original_and_removes_its_temporary_copy(&crate::storage::test_fixture_root());
    }
}
