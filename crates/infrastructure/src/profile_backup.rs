//! Codec and atomic file output for encrypted portable profile backups.

use age::secrecy::SecretString;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zeroize::{Zeroize, Zeroizing};

const FORMAT: &str = "campfire-profile";
const FORMAT_VERSION: u32 = 3;
/// Maximum plaintext size for a backup and its protected restore journal.
pub const MAX_PROFILE_PLAINTEXT_BYTES: u64 = 16 * 1024 * 1024;
/// The encrypted stream adds an age header and authentication tags to the payload.
pub const MAX_PROFILE_CIPHERTEXT_BYTES: u64 = MAX_PROFILE_PLAINTEXT_BYTES + 64 * 1024;
const MAX_SCRYPT_WORK_FACTOR: u8 = 20;
const EXPORT_SCRYPT_WORK_FACTOR: u8 = 18;

/// A passphrase that meets the export format's minimum length.
pub struct ExportPassword(SecretString);

impl ExportPassword {
    pub fn new(passphrase: Zeroizing<String>) -> Result<Self> {
        ensure!(
            passphrase.trim().chars().count() >= 12,
            "Пароль резервной копии должен содержать не менее 12 символов"
        );
        Ok(Self(age_passphrase(passphrase)))
    }
}

/// The snapshot of the locked profile, including its protocol-owned policies.
#[derive(Serialize)]
pub struct ExportProfile<'a, Access, Delegation> {
    format: &'static str,
    version: u32,
    settings: &'a RawValue,
    room_key: &'a [u8; 32],
    contacts_key: &'a [u8; 32],
    access_decisions: &'a [Access],
    admission_delegations: &'a [Delegation],
}

impl<'a, Access, Delegation> ExportProfile<'a, Access, Delegation> {
    pub fn new(
        settings: &'a RawValue,
        room_key: &'a [u8; 32],
        contacts_key: &'a [u8; 32],
        access_decisions: &'a [Access],
        admission_delegations: &'a [Delegation],
    ) -> Self {
        Self {
            format: FORMAT,
            version: FORMAT_VERSION,
            settings,
            room_key,
            contacts_key,
            access_decisions,
            admission_delegations,
        }
    }
}

/// A decoded payload. Its consumer validates settings and signed room policies.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(deserialize = "Access: Deserialize<'de>, Delegation: Deserialize<'de>"))]
pub struct DecodedProfile<'a, Access, Delegation> {
    format: &'a str,
    version: u32,
    #[serde(borrow)]
    pub settings: &'a RawValue,
    pub room_key: [u8; 32],
    pub contacts_key: [u8; 32],
    #[serde(default)]
    pub access_decisions: Vec<Access>,
    #[serde(default)]
    pub admission_delegations: Vec<Delegation>,
}

impl<Access, Delegation> Drop for DecodedProfile<'_, Access, Delegation> {
    fn drop(&mut self) {
        self.room_key.zeroize();
        self.contacts_key.zeroize();
    }
}

/// Read the compatible backup envelope without applying its profile contents.
pub fn decode<'a, Access, Delegation>(
    payload: &'a str,
) -> Result<DecodedProfile<'a, Access, Delegation>>
where
    Access: Deserialize<'a>,
    Delegation: Deserialize<'a>,
{
    ensure!(
        payload.len() as u64 <= MAX_PROFILE_PLAINTEXT_BYTES,
        "Профиль слишком большой"
    );
    let decoded: DecodedProfile<'a, Access, Delegation> =
        serde_json::from_str(payload).context("Повреждено содержимое профиля")?;
    ensure!(decoded.format == FORMAT, "Это не резервная копия Campfire");
    ensure!(
        matches!(decoded.version, 1..=3),
        "Неподдерживаемая версия резервной копии. Обновите Campfire"
    );
    ensure!(
        decoded.version != 1 || decoded.access_decisions.is_empty(),
        "Решения доступа требуют новую версию резервной копии"
    );
    ensure!(
        decoded.version == 3 || decoded.admission_delegations.is_empty(),
        "Старый формат профиля не содержит полномочий организаторов"
    );
    Ok(decoded)
}

struct BoundedSizeCounter {
    written: u64,
}

impl Write for BoundedSizeCounter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > MAX_PROFILE_PLAINTEXT_BYTES.saturating_sub(self.written) {
            return Err(std::io::Error::other(
                "Размер профиля превышает 16 МиБ. Копия не создана",
            ));
        }
        self.written += bytes.len() as u64;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Encrypt a complete profile and publish it under the portable data directory.
pub fn export<Access: Serialize, Delegation: Serialize>(
    data_root: &Path,
    payload: &ExportProfile<'_, Access, Delegation>,
    passphrase: ExportPassword,
) -> Result<PathBuf> {
    // Reject an oversized profile before running the KDF or retaining plaintext.
    serde_json::to_writer(BoundedSizeCounter { written: 0 }, payload)
        .context("Не удалось подготовить резервную копию")?;
    let mut recipient = age::scrypt::Recipient::new(passphrase.0);
    recipient.set_work_factor(EXPORT_SCRYPT_WORK_FACTOR);
    let encryptor =
        age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
            .context("Не удалось подготовить шифрование")?;
    let mut encrypted = encryptor
        .wrap_output(Vec::new())
        .context("Не удалось начать шифрование")?;
    serde_json::to_writer(&mut encrypted, payload).context("Не удалось зашифровать профиль")?;
    let ciphertext = encrypted
        .finish()
        .context("Не удалось завершить шифрование")?;
    ensure!(
        ciphertext.len() as u64 <= MAX_PROFILE_CIPHERTEXT_BYTES,
        "Зашифрованная копия превышает поддерживаемый размер. Копия не создана"
    );

    let directory = data_root.join("Backups");
    fs::create_dir_all(&directory).context("Не удалось создать папку резервных копий")?;
    let timestamp = jiff::Timestamp::now().as_second();
    let path = loop {
        let nonce: u64 = rand::random();
        let candidate = directory.join(format!("Campfire-profile-{timestamp}-{nonce:016x}.age"));
        if !candidate
            .try_exists()
            .context("Не удалось проверить имя резервной копии")?
        {
            break candidate;
        }
    };
    crate::storage::write_atomically(&path, &ciphertext)
        .context("Не удалось сохранить резервную копию")?;
    Ok(path)
}

/// Authenticate the entire encrypted stream before returning plaintext in zeroizing storage.
pub fn read_authenticated(path: &Path, password: Zeroizing<String>) -> Result<Zeroizing<String>> {
    let ciphertext = read_bounded(
        fs::File::open(path).context("Не удалось открыть копию")?,
        MAX_PROFILE_CIPHERTEXT_BYTES,
    )?;
    let decryptor =
        age::Decryptor::new(&ciphertext[..]).context("Не удалось прочитать зашифрованную копию")?;
    ensure!(
        decryptor.is_scrypt(),
        "Для этой копии требуется пароль Campfire"
    );
    let mut identity = age::scrypt::Identity::new(age_passphrase(password));
    identity.set_max_work_factor(MAX_SCRYPT_WORK_FACTOR);
    let reader = match decryptor.decrypt(std::iter::once(&identity as &dyn age::Identity)) {
        Ok(reader) => reader,
        Err(age::DecryptError::ExcessiveWork { required, .. }) => {
            anyhow::bail!(
                "Сложность шифрования этой копии превышает поддерживаемый предел ({required} вместо максимум {MAX_SCRYPT_WORK_FACTOR}). Пароль не проверялся; профиль не изменён"
            );
        }
        Err(error) => return Err(error).context("Неверный пароль или повреждённая копия"),
    };
    let mut plaintext = read_bounded(reader, MAX_PROFILE_PLAINTEXT_BYTES)
        .context("Не удалось проверить целостность копии")?;
    match String::from_utf8(std::mem::take(&mut *plaintext)) {
        Ok(text) => Ok(Zeroizing::new(text)),
        Err(error) => {
            error.into_bytes().zeroize();
            anyhow::bail!("Неверный формат профиля");
        }
    }
}

fn read_bounded(reader: impl Read, maximum_bytes: u64) -> Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::new());
    reader.take(maximum_bytes + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= maximum_bytes,
        "Профиль слишком большой"
    );
    Ok(bytes)
}

fn age_passphrase(mut passphrase: Zeroizing<String>) -> SecretString {
    SecretString::from(std::mem::take(&mut *passphrase))
}
