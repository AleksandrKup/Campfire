mod tests {
    #[test]
    fn signed_replacement_preserves_profile_and_backup_on_retry() -> anyhow::Result<()> {
        campfire_updater::test_support::signed_replacement_preserves_profile_and_backup_on_retry(
            &crate::storage::initialize()?.root,
        )
    }

    #[test]
    fn signatures_and_payload_are_checked_before_replacing_anything() -> anyhow::Result<()> {
        campfire_updater::test_support::signatures_and_payload_are_checked_before_replacing_anything(
            &crate::storage::initialize()?.root,
        )
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_replacement_resumes_when_windows_releases_the_executable() -> anyhow::Result<()>
    {
        campfire_updater::test_support::interrupted_replacement_resumes_when_windows_releases_the_executable(&crate::storage::initialize()?.root)
    }

    #[test]
    fn publisher_cannot_sign_a_non_x64_executable() -> anyhow::Result<()> {
        campfire_updater::test_support::publisher_cannot_sign_a_non_x64_executable(
            &crate::storage::initialize()?.root,
        )
    }
}

#[cfg(windows)]
mod github {
    mod tests {
        #[test]
        fn official_channel_rejects_a_manually_pinned_different_publisher() -> anyhow::Result<()> {
            campfire_updater::test_support::official_channel_rejects_a_manually_pinned_different_publisher(&crate::storage::initialize()?.root)
        }

        #[test]
        #[ignore = "Downloads and verifies the public signed Windows release from GitHub"]
        fn signed_public_release_download() -> anyhow::Result<()> {
            campfire_updater::test_support::signed_public_release_download(
                &crate::storage::initialize()?.root,
            )
        }
    }
}
