#[test]
fn windows_protection_preserves_active_and_recovery_keys_and_the_pending_import()
-> anyhow::Result<()> {
    campfire_infrastructure::profile_keys::tests::windows_protection_preserves_active_and_recovery_keys_and_the_pending_import(&crate::storage::test_fixture_root())
}

#[test]
fn a_partial_migration_resumes_and_corruption_never_generates_a_replacement_key()
-> anyhow::Result<()> {
    campfire_infrastructure::profile_keys::tests::a_partial_migration_resumes_and_corruption_never_generates_a_replacement_key(&crate::storage::test_fixture_root())
}

#[test]
fn altered_or_missing_policy_never_writes_an_existing_protected_key_in_plaintext()
-> anyhow::Result<()> {
    campfire_infrastructure::profile_keys::tests::altered_or_missing_policy_never_writes_an_existing_protected_key_in_plaintext(&crate::storage::test_fixture_root())
}

#[test]
fn truncated_dpapi_key_cannot_replace_identity() -> anyhow::Result<()> {
    campfire_infrastructure::profile_keys::tests::truncated_dpapi_key_cannot_replace_identity(
        &crate::storage::test_fixture_root(),
    )
}

#[test]
fn startup_rejects_truncated_dpapi_key_even_without_a_policy_file() -> anyhow::Result<()> {
    campfire_infrastructure::profile_keys::tests::startup_rejects_truncated_dpapi_key_even_without_a_policy_file(&crate::storage::test_fixture_root())
}
