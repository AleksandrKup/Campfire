#[cfg(windows)]
mod dpapi;
#[cfg(all(feature = "test-support", windows))]
#[doc(hidden)]
pub mod tests;

use crate::platform_files::is_redirected;
use anyhow::{Context, Result, ensure};
pub use campfire_application::session::Identity;
use campfire_application::session::IdentityStore;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Mutex,
};
use zeroize::Zeroizing;

const POLICY_FILE: &str = "key-protection.mode";
const PORTABLE: &[u8] = b"portable";
const WINDOWS_ACCOUNT: &[u8] = b"windows-account";
const HEADER: &[u8] = b"CampfireDPAPI\0";
const VERSION: u8 = 1;
const KEY_BYTES: usize = 32;
const DPAPI_OVERHEAD_LIMIT: usize = 64 * 1024;
static PROFILE_FILE_LOCK: Mutex<()> = Mutex::new(());

const IDENTITIES: [Identity; 2] = [Identity::Room, Identity::Contacts];
pub const SCHEDULED_PROFILE: &str = "profile-import.scheduled.json";
pub const PENDING_PROFILE: &str = "profile-import.pending.json";
pub const DEVICE_KEY: &str = "device.key";
pub const STAGED_HANDOFF: &str = "device-session.staged";
pub const COMMITTED_HANDOFF: &str = "device-session.committed";
pub const SESSION_RESUME: &str = "device-session.resume";

pub fn filename(identity: Identity) -> &'static str {
    match identity {
        Identity::Room => "identity.key",
        Identity::Contacts => "contacts.key",
    }
}

pub struct PortableIdentityStore;

impl IdentityStore for PortableIdentityStore {
    fn load_or_create(
        &self,
        directory: &Path,
        identity: Identity,
    ) -> std::result::Result<Zeroizing<[u8; KEY_BYTES]>, Box<dyn std::error::Error + Send + Sync>>
    {
        load_or_create(directory, identity).map_err(anyhow::Error::into_boxed_dyn_error)
    }
}

fn load_or_create(directory: &Path, identity: Identity) -> Result<Zeroizing<[u8; KEY_BYTES]>> {
    let _guard = lock_files()?;
    if let Some(key) = read_key(directory, identity)? {
        return Ok(key);
    }
    let key = Zeroizing::new(rand::random::<[u8; KEY_BYTES]>());
    write_in_current_mode(directory, &directory.join(filename(identity)), &key[..])?;
    Ok(key)
}

pub fn read_key(
    directory: &Path,
    identity: Identity,
) -> Result<Option<Zeroizing<[u8; KEY_BYTES]>>> {
    let Some(bytes) = read_secret_file(&directory.join(filename(identity)), KEY_BYTES)? else {
        return Ok(None);
    };
    ensure!(bytes.len() == KEY_BYTES, "Неверный размер файла ключа");
    let mut key = Zeroizing::new([0; KEY_BYTES]);
    key.copy_from_slice(&bytes);
    Ok(Some(key))
}

pub fn read_secret_file(
    path: &Path,
    maximum_plaintext: usize,
) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let Some((bytes, _)) = read_encoded(path, maximum_plaintext)? else {
        return Ok(None);
    };
    Ok(Some(bytes))
}

pub fn write_secret_file(directory: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    let _guard = lock_files()?;
    write_in_current_mode(directory, path, bytes)
}

pub fn enabled(directory: &Path) -> Result<bool> {
    Ok(protection_state(directory)?.unwrap_or(false))
}

#[cfg(windows)]
pub fn set_enabled(directory: &Path, enabled: bool) -> Result<()> {
    let _guard = lock_files()?;
    let rewrites = prepare_rewrites(directory, enabled)?;
    write_policy(directory, enabled)?;
    apply_rewrites(rewrites)?;
    finish_policy(directory, enabled)
}

pub fn resume(directory: &Path) -> Result<()> {
    let _guard = lock_files()?;
    if let Some(enabled) = protection_state(directory)? {
        apply_rewrites(prepare_rewrites(directory, enabled)?)?;
        finish_policy(directory, enabled)?;
    }
    Ok(())
}

fn lock_files() -> Result<std::sync::MutexGuard<'static, ()>> {
    PROFILE_FILE_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Хранилище ключей недоступно"))
}

fn protection_state(directory: &Path) -> Result<Option<bool>> {
    let Some((policy, protected)) =
        read_encoded(&directory.join(POLICY_FILE), WINDOWS_ACCOUNT.len())?
    else {
        return infer_existing_protection(directory);
    };
    ensure!(protected, "Повреждён режим защиты ключей");
    match policy.as_slice() {
        WINDOWS_ACCOUNT => Ok(Some(true)),
        PORTABLE => Ok(Some(false)),
        _ => anyhow::bail!("Повреждён режим защиты ключей"),
    }
}

fn infer_existing_protection(directory: &Path) -> Result<Option<bool>> {
    for filename in [
        filename(Identity::Room),
        filename(Identity::Contacts),
        DEVICE_KEY,
        PENDING_PROFILE,
        SCHEDULED_PROFILE,
        STAGED_HANDOFF,
        COMMITTED_HANDOFF,
        SESSION_RESUME,
    ] {
        let mut file = match open_secret(&directory.join(filename)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let mut prefix = [0; HEADER.len()];
        match file.read_exact(&mut prefix) {
            Ok(()) if prefix.as_slice() == HEADER => return Ok(Some(true)),
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(None)
}

fn write_policy(directory: &Path, enabled: bool) -> Result<()> {
    let marker = if enabled { WINDOWS_ACCOUNT } else { PORTABLE };
    let protected = encode(marker, true)?;
    crate::storage::write_atomically(&directory.join(POLICY_FILE), &protected)
}

fn finish_policy(directory: &Path, enabled: bool) -> Result<()> {
    let marker = directory.join(POLICY_FILE);
    if enabled {
        if !marker.try_exists()? {
            write_policy(directory, true)?;
        }
    } else {
        fs::remove_file(marker).context("Не удалось завершить переход в переносимый режим")?;
    }
    Ok(())
}

fn write_in_current_mode(directory: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    let encoded = encode(bytes, enabled(directory)?)?;
    crate::storage::write_atomically(path, &encoded)
}

fn encode(bytes: &[u8], protected: bool) -> Result<Zeroizing<Vec<u8>>> {
    if !protected {
        return Ok(Zeroizing::new(bytes.to_vec()));
    }
    seal_protected(bytes)
}

#[cfg(target_os = "linux")]
fn seal_protected(_: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    anyhow::bail!("Для переноса ключей Windows используйте зашифрованную копию профиля")
}

#[cfg(windows)]
fn seal_protected(bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let ciphertext = dpapi::seal(bytes)?;
    let encoded_size = HEADER.len() + 1 + ciphertext.len();
    ensure!(
        encoded_size <= bytes.len() + DPAPI_OVERHEAD_LIMIT,
        "Защищённые данные слишком велики"
    );
    let mut encoded = Zeroizing::new(Vec::with_capacity(encoded_size));
    encoded.extend_from_slice(HEADER);
    encoded.push(VERSION);
    encoded.extend_from_slice(&ciphertext);
    Ok(encoded)
}

fn read_encoded(
    path: &Path,
    maximum_plaintext: usize,
) -> Result<Option<(Zeroizing<Vec<u8>>, bool)>> {
    let file = match open_secret(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let maximum_stored = maximum_plaintext + DPAPI_OVERHEAD_LIMIT;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take((maximum_stored + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= maximum_stored,
        "Файл защищённых данных слишком велик"
    );
    let (plaintext, protected) = if let Some(envelope) = bytes.strip_prefix(HEADER) {
        ensure!(
            envelope.first() == Some(&VERSION),
            "Неподдерживаемая версия защиты ключей"
        );
        (open_protected(&envelope[1..])?, true)
    } else {
        (bytes, false)
    };
    ensure!(
        plaintext.len() <= maximum_plaintext,
        "Файл закрытых данных слишком велик"
    );
    Ok(Some((plaintext, protected)))
}

#[cfg(windows)]
fn open_protected(bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    dpapi::open(bytes)
}

#[cfg(target_os = "linux")]
fn open_protected(_: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    anyhow::bail!("Файл защищён учётной записью Windows. Восстановите зашифрованную копию профиля")
}

#[cfg(windows)]
fn open_secret(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(target_os = "linux")]
fn open_secret(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let file = File::from(open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.nlink() != 1
        || metadata.uid() != rustix::process::geteuid().as_raw()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Файл ключа должен принадлежать текущему пользователю",
        ));
    }
    if metadata.mode() & 0o077 != 0 {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

fn prepare_rewrites(directory: &Path, enabled: bool) -> Result<Vec<(PathBuf, Zeroizing<Vec<u8>>)>> {
    let mut files = Vec::new();
    for identity in IDENTITIES {
        files.push((directory.join(filename(identity)), KEY_BYTES));
    }
    files.push((directory.join(DEVICE_KEY), KEY_BYTES));
    for journal in [
        PENDING_PROFILE,
        SCHEDULED_PROFILE,
        STAGED_HANDOFF,
        COMMITTED_HANDOFF,
        SESSION_RESUME,
    ] {
        files.push((
            directory.join(journal),
            crate::profile_backup::MAX_PROFILE_PLAINTEXT_BYTES as usize,
        ));
    }
    let recovery = directory.join("Recovery");
    if is_plain_directory(&recovery)? {
        for entry in fs::read_dir(recovery)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("profile-before-import-")
                && is_plain_directory(&entry.path())?
            {
                for identity in IDENTITIES {
                    files.push((entry.path().join(filename(identity)), KEY_BYTES));
                }
            }
        }
    }
    let mut rewrites = Vec::new();
    for (path, maximum) in files {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        ensure!(
            metadata.is_file() && !is_redirected(&metadata),
            "Файл ключей должен находиться в папке профиля"
        );
        if let Some((bytes, protected)) = read_encoded(&path, maximum).with_context(|| {
            format!(
                "Не удалось прочитать {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        })? {
            if maximum == KEY_BYTES {
                ensure!(bytes.len() == KEY_BYTES, "Неверный размер файла ключа");
            }
            if enabled != protected {
                rewrites.push((path, encode(&bytes, enabled)?));
            }
        }
    }
    Ok(rewrites)
}

fn is_plain_directory(path: &Path) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    Ok(metadata.is_dir() && !is_redirected(&metadata))
}

fn apply_rewrites(rewrites: Vec<(PathBuf, Zeroizing<Vec<u8>>)>) -> Result<()> {
    for (path, bytes) in rewrites {
        crate::storage::write_atomically(&path, &bytes)
            .context("Не удалось завершить обновление защиты ключей")?;
    }
    Ok(())
}
