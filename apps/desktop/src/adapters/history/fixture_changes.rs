mod tests {
    use campfire_infrastructure::history::rooms::test_support;

    #[test]
    fn grouped_caption_edits_and_deletion_survive_a_history_rewrite() {
        test_support::grouped_caption_edits_and_deletion_survive_a_history_rewrite(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn an_incoming_deletion_retries_rewrite_or_append_conflicts_without_changing_its_version() {
        test_support::an_incoming_deletion_retries_rewrite_or_append_conflicts_without_changing_its_version(&crate::storage::test_fixture_root());
    }

    #[test]
    fn permanent_save_errors_do_not_retry_and_a_busy_wait_can_be_cancelled() {
        test_support::permanent_save_errors_do_not_retry_and_a_busy_wait_can_be_cancelled(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn edits_preserve_other_authors_receipts_unknown_fields_and_concurrent_appends() {
        test_support::edits_preserve_other_authors_receipts_unknown_fields_and_concurrent_appends(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn another_rewrite_and_cancellation_cannot_commit_a_stale_edit() {
        test_support::another_rewrite_and_cancellation_cannot_commit_a_stale_edit(
            &crate::storage::test_fixture_root(),
        );
    }

    #[test]
    fn future_revision_records_survive_edit_attempts_and_retention_cleanup() {
        test_support::future_revision_records_survive_edit_attempts_and_retention_cleanup(
            &crate::storage::test_fixture_root(),
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_busy_append_tail_and_failed_replace_keep_the_previous_history() {
        test_support::a_busy_append_tail_and_failed_replace_keep_the_previous_history(
            &crate::storage::test_fixture_root(),
        );
    }
}
