//! Filesystem locations for the two permanent, isolated fixture slots.

use super::{DataPaths, executable_directory};
use std::{io, path::PathBuf};

/// Apply the fixture runner's profile selection to the portable data layout.
pub fn initialize_fixture() -> io::Result<DataPaths> {
    let directory = executable_directory()?;
    let directory = test_profile_directory(
        &directory,
        std::env::var_os("CAMPFIRE_TEST_PROFILE").as_deref(),
    )?;
    DataPaths::in_directory(&directory)
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_fixture_root() -> PathBuf {
    let root = initialize_fixture()
        .expect("locate test profile")
        .settings
        .join("Diagnostics/Fixtures");
    std::fs::create_dir_all(&root).expect("create test fixture directory");
    root
}

fn test_profile_directory(
    directory: &std::path::Path,
    profile: Option<&std::ffi::OsStr>,
) -> io::Result<PathBuf> {
    let Some(profile) = profile else {
        return Ok(directory.to_path_buf());
    };
    let profile = profile
        .to_str()
        .filter(|profile| {
            !profile.is_empty()
                && profile.len() <= 32
                && profile
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Некорректное имя тестового профиля",
            )
        })?;
    Ok(directory.join("DataCampfire/Profiles").join(profile))
}

/// Require the runner to be installed in one of the permanent slots.
pub fn validate_ui_fixture_directory() -> anyhow::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_profiles_stay_inside_the_test_executables_data_folder() {
        let directory = std::path::Path::new(r"C:\synthetic-test-slot");
        assert_eq!(test_profile_directory(directory, None).unwrap(), directory);
        let selected =
            test_profile_directory(directory, Some(std::ffi::OsStr::new("appearance-1"))).unwrap();
        assert_eq!(
            selected,
            directory.join("DataCampfire/Profiles/appearance-1")
        );
        for invalid in ["", "../outside", "a/b", "a\\b", "C:outside", "a b", "🔥"] {
            assert!(
                test_profile_directory(directory, Some(std::ffi::OsStr::new(invalid))).is_err()
            );
        }
    }
}
