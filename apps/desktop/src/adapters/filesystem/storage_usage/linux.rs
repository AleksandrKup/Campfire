use super::LocalCopy;
use anyhow::{Context, Result, ensure};
use rustix::fs::{AtFlags, CWD, Mode, OFlags, RenameFlags, openat, renameat_with, unlinkat};
use std::{fs::File, os::unix::fs::MetadataExt, path::Path};

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const READ_FILE: OFlags = OFlags::RDONLY
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Clone, PartialEq, Eq)]
pub(super) struct FileIdentity {
    device: u64,
    inode: u64,
    modified: (i64, i64),
    changed: (i64, i64),
    pub(super) size: u64,
}

impl FileIdentity {
    fn matches_renamed(&self, renamed: &Self) -> bool {
        self.device == renamed.device
            && self.inode == renamed.inode
            && self.modified == renamed.modified
            && self.size == renamed.size
    }
}

pub(super) fn identity(file: &File) -> Result<FileIdentity> {
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Копия не является обычным файлом");
    Ok(FileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
        modified: (metadata.mtime(), metadata.mtime_nsec()),
        changed: (metadata.ctime(), metadata.ctime_nsec()),
        size: metadata.len(),
    })
}

pub(super) fn open_copy(path: &Path) -> std::io::Result<File> {
    Ok(openat(CWD, path, READ_FILE, Mode::empty())
        .map_err(std::io::Error::from)?
        .into())
}

pub(super) fn remove_verified_copy(
    root: &Path,
    copy: &LocalCopy,
    attachment: &str,
    name: &str,
) -> Result<()> {
    let root = openat(CWD, root, DIRECTORY, Mode::empty())?;
    let files = openat(&root, "Files", DIRECTORY, Mode::empty())?;
    let received = openat(&files, "Received", DIRECTORY, Mode::empty())?;
    let directory = openat(&received, attachment, DIRECTORY, Mode::empty())?;
    let lock = File::from(openat(
        &directory,
        crate::networking::files::DOWNLOAD_LOCK_FILE,
        OFlags::RDWR | OFlags::CREATE | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    identity(&lock)?;
    lock.try_lock().map_err(|_| {
        anyhow::anyhow!("Передача этого файла ещё выполняется. Повтори после её завершения")
    })?;
    let opened = File::from(openat(&directory, name, READ_FILE, Mode::empty())?);
    ensure!(
        identity(&opened)? == copy.identity,
        "Файл изменился после подсчёта. Обнови список перед удалением"
    );
    let hidden = format!(".remove-{:032x}", rand::random::<u128>());
    renameat_with(
        &directory,
        name,
        &directory,
        &hidden,
        RenameFlags::NOREPLACE,
    )?;
    let current = openat(&directory, &hidden, READ_FILE, Mode::empty())
        .map(File::from)
        .map_err(anyhow::Error::from)
        .and_then(|file| identity(&file));
    if current.is_ok_and(|current| copy.identity.matches_renamed(&current)) {
        if let Err(error) = unlinkat(&directory, &hidden, AtFlags::empty()) {
            renameat_with(
                &directory,
                &hidden,
                &directory,
                name,
                RenameFlags::NOREPLACE,
            )
            .with_context(|| format!("Не удалось вернуть файл из {hidden}"))?;
            return Err(error.into());
        }
        return Ok(());
    }
    renameat_with(
        &directory,
        &hidden,
        &directory,
        name,
        RenameFlags::NOREPLACE,
    )
    .with_context(|| format!("Не удалось вернуть файл из {hidden}"))?;
    anyhow::bail!("Файл изменился после подсчёта. Обнови список перед удалением")
}
