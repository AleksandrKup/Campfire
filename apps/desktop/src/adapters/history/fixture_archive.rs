mod tests {
    use campfire_infrastructure::history::rooms::test_support;

    #[test]
    fn searches_all_files_with_stable_pagination_context_and_bounded_corrupt_records() {
        test_support::searches_all_files_with_stable_pagination_context_and_bounded_corrupt_records(
            &crate::storage::test_fixture_root(),
        );
    }
}
