use anyhow::Context;
use campfire_updater::{create_signing_key, run_installer, sign_package};

#[cfg(not(test))]
pub use campfire_updater::remove_installer;

pub fn run_command() -> anyhow::Result<bool> {
    use std::path::PathBuf;

    let mut arguments = std::env::args_os().skip(1);
    match arguments
        .next()
        .as_deref()
        .and_then(|argument| argument.to_str())
    {
        Some("--apply-portable-update") => {
            let (Some(installed_name), Some(manifest), Some(approval), Some(running_pid), None) = (
                arguments.next(),
                arguments.next(),
                arguments.next(),
                arguments.next(),
                arguments.next(),
            ) else {
                anyhow::bail!("Не хватает параметров установки обновления");
            };
            let approval = approval
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("Некорректное подтверждение обновления"))?;
            let running_pid = running_pid
                .to_str()
                .and_then(|identifier| identifier.parse::<u32>().ok())
                .filter(|identifier| *identifier != 0)
                .ok_or_else(|| anyhow::anyhow!("Некорректный идентификатор Campfire"))?;
            run_installer(
                &installed_name,
                &PathBuf::from(manifest),
                approval,
                running_pid,
                |install_directory| {
                    let session_instance =
                        crate::desktop_integration::InstanceGuard::acquire_for_update()?
                            .context("Закройте Campfire перед обновлением")?;
                    let paths = crate::storage::DataPaths::in_directory(install_directory)?;
                    Ok((paths.lock_instance()?, session_instance))
                },
            )?;
        }
        Some("--create-update-key") => {
            let (Some(key_file), None) = (arguments.next(), arguments.next()) else {
                anyhow::bail!("Укажите путь для закрытого ключа с расширением .key");
            };
            create_signing_key(&PathBuf::from(key_file))?;
        }
        Some(command @ ("--sign-portable-update" | "--sign-official-update")) => {
            let (Some(directory), Some(sequence), Some(key_file), None) = (
                arguments.next(),
                arguments.next(),
                arguments.next(),
                arguments.next(),
            ) else {
                anyhow::bail!("Укажите каталог сборки, номер выпуска и файл закрытого ключа");
            };
            let sequence = sequence
                .to_str()
                .and_then(|number| number.parse().ok())
                .ok_or_else(|| anyhow::anyhow!("Некорректный номер выпуска"))?;
            sign_package(
                &PathBuf::from(directory),
                sequence,
                &PathBuf::from(key_file),
                command == "--sign-official-update",
            )?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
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

#[cfg(all(test, windows))]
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
