mod checkpoint {
    mod tests {
        use campfire_infrastructure::history::rooms::test_support;

        #[test]
        fn persisted_history_checkpoint_reads_only_appended_tail_and_refreshes_after_rewrite() {
            test_support::persisted_history_checkpoint_reads_only_appended_tail_and_refreshes_after_rewrite(
        &crate::storage::test_fixture_root(),
    );
        }
    }
}
