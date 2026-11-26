use campfire_infrastructure::steam::test_support;

#[test]
fn imports_only_the_selected_accounts_cached_avatar() -> anyhow::Result<()> {
    test_support::imports_only_the_selected_accounts_cached_avatar(
        &crate::storage::test_fixture_root(),
    )
}

#[test]
fn selects_most_recent_account_and_handles_escaped_names() {
    test_support::selects_most_recent_account_and_handles_escaped_names();
}

#[test]
fn missing_or_corrupt_steam_is_optional() {
    test_support::missing_or_corrupt_steam_is_optional();
}
