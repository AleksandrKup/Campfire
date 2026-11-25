//! Verify that fixtures run from their permanent, isolated slot.

pub(crate) fn validate_ui_fixture_directory() -> anyhow::Result<()> {
    let executable = std::env::current_exe()?;
    #[cfg(windows)]
    anyhow::ensure!(
        executable
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|name| name.eq_ignore_ascii_case("Campfire-test.exe")),
        "Native fixtures must use the permanent Campfire-test.exe filename"
    );
    let directory = executable
        .parent()
        .ok_or_else(|| anyhow::anyhow!("No test executable directory"))?
        .canonicalize()?;
    let fixture_root = option_env!("CAMPFIRE_TEST_RUNNER_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-fixtures")
        })
        .canonicalize()?;
    anyhow::ensure!(
        ["slot-1", "slot-2"]
            .iter()
            .any(|slot| directory == fixture_root.join(slot)),
        "UI tests must run from one of the two permanent test slots"
    );
    Ok(())
}
