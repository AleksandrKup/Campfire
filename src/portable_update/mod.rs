#[cfg(windows)]
mod github;
mod install;
mod package;

#[cfg(windows)]
pub(crate) use github::{GithubRelease, check_latest, download};
#[cfg(not(test))]
pub use install::remove_installer;
pub use install::{checked_release, launch_installer, pin_publisher, publisher_is_pinned};

#[cfg(test)]
mod tests;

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
            install::run_installer(
                &installed_name,
                &PathBuf::from(manifest),
                approval,
                running_pid,
            )?;
            rfd::MessageDialog::new()
                .set_title("Обновление Campfire")
                .set_description("Обновление установлено. Откройте Campfire снова.")
                .show();
        }
        Some("--create-update-key") => {
            let (Some(key_file), None) = (arguments.next(), arguments.next()) else {
                anyhow::bail!("Укажите путь для закрытого ключа с расширением .key");
            };
            package::create_signing_key(&PathBuf::from(key_file))?;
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
            package::sign_package(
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
