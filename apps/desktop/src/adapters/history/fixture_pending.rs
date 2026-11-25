mod tests {
    #[test]
    fn unwritten_history_rows_reload_and_survive_ordered_retry() {
        campfire_infrastructure::history::rooms::test_support::unwritten_history_rows_reload_and_survive_ordered_retry(
        &crate::storage::test_fixture_root(),
    );
    }
}
