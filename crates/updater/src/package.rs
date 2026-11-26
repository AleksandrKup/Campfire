use anyhow::{Context, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use iroh_base::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::io::SeekFrom;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::Path,
};
use zeroize::Zeroizing;

#[cfg(windows)]
pub(super) const EXECUTABLE_NAME: &str = "Campfire.exe";
#[cfg(target_os = "linux")]
pub(super) const EXECUTABLE_NAME: &str = "Campfire";
pub(super) const MANIFEST_NAME: &str = "Campfire.update.json";
const SIGNATURE_DOMAIN: &[u8] = b"Campfire portable update v1\0";
#[cfg(windows)]
const RELEASE_FORMAT: &str = "campfire-windows-x64-v1";
#[cfg(target_os = "linux")]
const RELEASE_FORMAT: &str = "campfire-linux-x64-v1";
const MAX_EXECUTABLE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRelease {
    format: String,
    pub sequence: u64,
    pub(super) executable_bytes: u64,
    executable_sha256: [u8; 32],
}

impl UpdateRelease {
    pub fn approval(&self) -> anyhow::Result<String> {
        Ok(STANDARD.encode(Sha256::digest(self.signature_message()?)))
    }

    fn signature_message(&self) -> anyhow::Result<Vec<u8>> {
        let mut message = SIGNATURE_DOMAIN.to_vec();
        serde_json::to_writer(&mut message, self)?;
        Ok(message)
    }

    fn validate(&self) -> anyhow::Result<()> {
        ensure!(
            self.format == RELEASE_FORMAT,
            "Неподдерживаемый формат обновления"
        );
        ensure!(self.sequence > 0, "Некорректный номер выпуска");
        ensure!(
            (1..=MAX_EXECUTABLE_BYTES).contains(&self.executable_bytes),
            "Недопустимый размер EXE обновления"
        );
        Ok(())
    }

    pub(super) fn verify_executable(
        &self,
        path: &Path,
        destination: &mut impl Write,
    ) -> anyhow::Result<()> {
        let mut executable = File::open(path).context("Не удалось открыть EXE обновления")?;
        ensure!(
            executable.metadata()?.len() == self.executable_bytes,
            "Размер EXE отличается от подписанного"
        );
        check_executable(&mut executable)?;
        let (bytes, hash) =
            copy_and_hash(&mut executable.take(self.executable_bytes + 1), destination)?;
        ensure!(
            bytes == self.executable_bytes && hash == self.executable_sha256,
            "Контрольная сумма EXE не совпадает с подписанной"
        );
        Ok(())
    }

    pub(super) fn matches_installed(&self, path: &Path) -> anyhow::Result<bool> {
        let executable = File::open(path).context("Не удалось открыть установленный Campfire")?;
        if executable.metadata()?.len() != self.executable_bytes {
            return Ok(false);
        }
        let (bytes, hash) = copy_and_hash(
            &mut executable.take(self.executable_bytes + 1),
            &mut io::sink(),
        )?;
        Ok(bytes == self.executable_bytes && hash == self.executable_sha256)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SignedRelease {
    release: UpdateRelease,
    signature: String,
}

pub(super) fn verified_manifest(
    path: &Path,
    publisher: PublicKey,
) -> anyhow::Result<UpdateRelease> {
    let manifest =
        read_small_file(path, 4096).context("Не удалось прочитать манифест обновления")?;
    verified_manifest_bytes(&manifest, publisher)
}

pub(super) fn verified_manifest_bytes(
    manifest: &[u8],
    publisher: PublicKey,
) -> anyhow::Result<UpdateRelease> {
    let signed: SignedRelease =
        serde_json::from_slice(manifest).context("Некорректный манифест обновления")?;
    let signature = STANDARD
        .decode(signed.signature)
        .context("Некорректная подпись обновления")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("Некорректный размер подписи обновления"))?;
    publisher
        .verify(
            &signed.release.signature_message()?,
            &iroh_base::Signature::from_bytes(&signature),
        )
        .context("Подпись не соответствует доверенному ключу издателя")?;
    signed.release.validate()?;
    Ok(signed.release)
}

#[cfg(feature = "test-support")]
pub(super) fn sign_distribution(
    directory: &Path,
    sequence: u64,
    key_file: &Path,
) -> anyhow::Result<()> {
    sign_package(directory, sequence, key_file, false)
}

/// Signs a release manifest for the executable in the supplied directory.
pub fn sign_package(
    directory: &Path,
    sequence: u64,
    key_file: &Path,
    official: bool,
) -> anyhow::Result<()> {
    let private_bytes = Zeroizing::new(read_small_file(key_file, 32)?);
    let key =
        SecretKey::try_from(private_bytes.as_slice()).context("Некорректный закрытый ключ")?;
    #[cfg(windows)]
    if official {
        ensure!(
            key.public() == super::github::publisher()?,
            "Ключ подписи не принадлежит официальному издателю"
        );
    }
    #[cfg(not(windows))]
    ensure!(!official, "Публичный канал выпускает только Windows x64");
    #[cfg(windows)]
    if key.public() == super::github::publisher()? {
        ensure!(
            sequence == super::github::BUILTIN_SEQUENCE,
            "Номер официального выпуска должен совпадать с номером в клиенте"
        );
    }
    let mut executable = File::open(directory.join(EXECUTABLE_NAME))?;
    check_executable(&mut executable)?;
    let (executable_bytes, executable_sha256) = copy_and_hash(
        &mut executable.take(MAX_EXECUTABLE_BYTES + 1),
        &mut io::sink(),
    )?;
    let release = UpdateRelease {
        sequence,
        format: RELEASE_FORMAT.into(),
        executable_bytes,
        executable_sha256,
    };
    release.validate()?;
    let signature = STANDARD.encode(key.sign(&release.signature_message()?).to_bytes());
    campfire_infrastructure::storage::write_atomically(
        &directory.join(MANIFEST_NAME),
        &serde_json::to_vec_pretty(&SignedRelease { release, signature })?,
    )
}

/// Creates a new signing key and its companion public key.
pub fn create_signing_key(key_file: &Path) -> anyhow::Result<()> {
    ensure!(
        key_file
            .extension()
            .is_some_and(|extension| extension == "key"),
        "Закрытый ключ должен иметь расширение .key"
    );
    let key = SecretKey::generate();
    let key_bytes = Zeroizing::new(key.to_bytes());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut private_file = options.open(key_file)?;
    let result = (|| {
        private_file.write_all(key_bytes.as_slice())?;
        private_file.sync_all()?;
        let mut public_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(key_file.with_extension("pub"))?;
        public_file.write_all(key.public().to_string().as_bytes())?;
        public_file.sync_all()
    })();
    drop(private_file);
    if result.is_err() {
        let _ = fs::remove_file(key_file);
    }
    result.context("Не удалось сохранить ключ издателя")
}

pub(super) fn read_small_file(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Файл слишком большой",
        ));
    }
    Ok(bytes)
}

#[cfg(windows)]
fn check_executable(executable: &mut File) -> anyhow::Result<()> {
    let mut dos_header = [0; 64];
    executable
        .read_exact(&mut dos_header)
        .context("Не прочитан заголовок EXE")?;
    let header_offset = u32::from_le_bytes(dos_header[60..64].try_into()?);
    ensure!(
        &dos_header[..2] == b"MZ" && (64..=1024 * 1024).contains(&header_offset),
        "Некорректный заголовок EXE"
    );
    executable.seek(SeekFrom::Start(u64::from(header_offset)))?;
    let mut pe_header = [0; 26];
    executable
        .read_exact(&mut pe_header)
        .context("Не прочитан заголовок PE")?;
    let optional_header_size = u16::from_le_bytes(pe_header[20..22].try_into()?);
    let characteristics = u16::from_le_bytes(pe_header[22..24].try_into()?);
    ensure!(
        &pe_header[..4] == b"PE\0\0"
            && pe_header[4..6] == 0x8664_u16.to_le_bytes()
            && optional_header_size >= 2
            && characteristics & 0x2002 == 0x0002
            && pe_header[24..26] == 0x020b_u16.to_le_bytes(),
        "Обновление должно содержать EXE для Windows x64"
    );
    executable.rewind()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn check_executable(executable: &mut File) -> anyhow::Result<()> {
    let mut header = [0; 64];
    executable
        .read_exact(&mut header)
        .context("Не прочитан заголовок ELF")?;
    let file_kind = u16::from_le_bytes(header[16..18].try_into()?);
    ensure!(
        &header[..7] == b"\x7fELF\x02\x01\x01"
            && matches!(file_kind, 2 | 3)
            && header[18..20] == 62_u16.to_le_bytes()
            && u64::from_le_bytes(header[24..32].try_into()?) != 0,
        "Обновление должно содержать исполняемый ELF для Linux x64"
    );
    executable.rewind()?;
    Ok(())
}

fn copy_and_hash(
    source: &mut impl Read,
    destination: &mut impl Write,
) -> io::Result<(u64, [u8; 32])> {
    let mut digest = Sha256::new();
    let mut bytes = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        let read = source.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        destination.write_all(&buffer[..read])?;
        digest.update(&buffer[..read]);
        bytes += read as u64;
    }
    Ok((bytes, digest.finalize().into()))
}
