use super::{
    install::github_manifest,
    package::{EXECUTABLE_NAME, MANIFEST_NAME, UpdateRelease},
};
use anyhow::{Context, ensure};
use reqwest::Client;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const RELEASES: &str = "https://github.com/AleksandrKup/Campfire-Releases/releases";
pub(super) const BUILTIN_SEQUENCE: u64 = 25;

pub(super) fn publisher() -> anyhow::Result<iroh::PublicKey> {
    include_str!("publisher.pub")
        .trim()
        .parse()
        .context("Некорректный встроенный ключ издателя")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GithubRelease {
    pub(crate) release: UpdateRelease,
    manifest: Vec<u8>,
}

fn client() -> anyhow::Result<Client> {
    // Iroh already uses ring. reqwest's rustls-no-provider feature requires
    // an installed default even when the user checks before joining a room.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    Ok(Client::builder()
        .user_agent("Campfire-Updater")
        .https_only(true)
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()?)
}

async fn fetch(
    url: String,
    timeout: Duration,
    limit: u64,
    output: &mut impl Write,
) -> anyhow::Result<u64> {
    let mut response = client()?
        .get(url)
        .timeout(timeout)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)
        .context("Не удалось получить файл выпуска с GitHub")?;
    ensure!(
        response.content_length().is_none_or(|size| size <= limit),
        "Файл выпуска превышает допустимый размер"
    );
    let mut bytes = 0_u64;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        bytes += chunk.len() as u64;
        ensure!(bytes <= limit, "Файл выпуска превышает допустимый размер");
        output.write_all(&chunk)?;
    }
    Ok(bytes)
}

fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

fn latest(data: &Path) -> anyhow::Result<GithubRelease> {
    let mut manifest = Vec::new();
    runtime()?.block_on(fetch(
        format!("{RELEASES}/latest/download/{MANIFEST_NAME}"),
        Duration::from_secs(25),
        4096,
        &mut manifest,
    ))?;
    let release = github_manifest(data, &manifest)?;
    Ok(GithubRelease { release, manifest })
}

pub(crate) fn check_latest(data: &Path, automatic: bool) -> anyhow::Result<Option<GithubRelease>> {
    let latest = latest(data)?;
    if automatic && latest.release.sequence <= BUILTIN_SEQUENCE {
        return Ok(None);
    }
    // A manually copied official EXE may have no saved sequence yet.
    let current = latest
        .release
        .matches_installed(&std::env::current_exe()?)?;
    Ok((!current).then_some(latest))
}

pub(crate) fn download(data: &Path, selected: &GithubRelease) -> anyhow::Result<PathBuf> {
    let release = github_manifest(data, &selected.manifest)?;
    ensure!(release == selected.release, "Выбранный выпуск изменился");
    let directory = data.join("Updates").join("GitHub");
    fs::create_dir_all(&directory)?;
    let partial = directory.join("download.partial");
    let manifest = directory.join(MANIFEST_NAME);
    let result = (|| {
        let mut output = File::create(&partial)?;
        // The latest tag may change after confirmation. Fetch the approved sequence.
        let url = format!(
            "{RELEASES}/download/windows-{}/{EXECUTABLE_NAME}",
            release.sequence
        );
        let bytes = runtime()?.block_on(fetch(
            url,
            Duration::from_secs(300),
            release.executable_bytes,
            &mut output,
        ))?;
        ensure!(
            bytes == release.executable_bytes,
            "Файл выпуска загружен не полностью"
        );
        output.sync_all()?;
        drop(output);
        release.verify_executable(&partial, &mut io::sink())?;
        fs::rename(&partial, directory.join(EXECUTABLE_NAME))?;
        crate::storage::write_atomically(&manifest, &selected.manifest)?;
        Ok(manifest)
    })();
    if result.is_err() {
        let _ = fs::remove_file(partial);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::DataPaths;

    #[test]
    fn official_channel_rejects_a_manually_pinned_different_publisher() -> anyhow::Result<()> {
        let data = DataPaths::initialize()?
            .root
            .join(crate::networking::room::random_id());
        fs::create_dir_all(&data)?;
        let other = data.join("other.pub");
        fs::write(&other, iroh::SecretKey::generate().public().to_string())?;
        crate::portable_update::pin_publisher(&data, &other)?;
        let error = github_manifest(&data, b"{}").unwrap_err();
        assert!(error.to_string().contains("другой издатель"));
        fs::remove_dir_all(data)?;
        Ok(())
    }

    #[test]
    #[ignore = "Downloads and verifies the public signed Windows release from GitHub"]
    fn signed_public_release_download() -> anyhow::Result<()> {
        let data = DataPaths::initialize()?
            .root
            .join(crate::networking::room::random_id());
        let release = latest(&data)?;
        let manifest = download(&data, &release)?;
        assert_eq!(
            crate::portable_update::checked_release(&data, &manifest)?,
            release.release
        );
        // Exercise the same replacement and backup paths as the installer,
        // entirely inside the test profile. The staged EXE is never launched.
        let installed = data.join(EXECUTABLE_NAME);
        let previous = b"previous fixture executable";
        fs::write(&installed, previous)?;
        let updates = data.join("Updates");
        crate::portable_update::install::apply(
            &updates,
            &installed,
            &manifest,
            &release.release.approval()?,
        )?;
        assert!(release.release.matches_installed(&installed)?);
        assert_eq!(
            fs::read(updates.join(crate::portable_update::install::PREVIOUS_EXECUTABLE))?,
            previous
        );
        println!(
            "Verified public release {} ({} bytes)",
            release.release.sequence, release.release.executable_bytes
        );
        fs::remove_dir_all(data)?;
        Ok(())
    }
}
