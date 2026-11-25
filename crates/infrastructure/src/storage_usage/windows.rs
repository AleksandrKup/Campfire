use super::{DOWNLOAD_LOCK_FILE, LocalCopy, ordinary_directory};
use ::windows::Win32::{
    Foundation::{GENERIC_READ, HANDLE},
    Storage::FileSystem::*,
};
use anyhow::{Result, ensure};
use std::{
    fs::{self, File},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct FileIdentity {
    volume: u32,
    index: u64,
    created: u64,
    modified: u64,
    pub(super) size: u64,
}

pub(super) fn identity(file: &File) -> Result<FileIdentity> {
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information) }?;
    ensure!(
        information.dwFileAttributes
            & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0)
            == 0,
        "Копия не является обычным файлом"
    );
    let pair = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
    Ok(FileIdentity {
        volume: information.dwVolumeSerialNumber,
        index: pair(information.nFileIndexHigh, information.nFileIndexLow),
        created: pair(
            information.ftCreationTime.dwHighDateTime,
            information.ftCreationTime.dwLowDateTime,
        ),
        modified: pair(
            information.ftLastWriteTime.dwHighDateTime,
            information.ftLastWriteTime.dwLowDateTime,
        ),
        size: pair(information.nFileSizeHigh, information.nFileSizeLow),
    })
}

pub(super) fn open_copy(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

pub(super) fn remove_verified_copy(
    root: &Path,
    copy: &LocalCopy,
    id: &str,
    _name: &str,
) -> Result<()> {
    ordinary_directory(root)?;
    let files = root.join("Files");
    let received = files.join("Received");
    let directory = received.join(id);
    for path in [&files, &received, &directory] {
        ordinary_directory(path)?;
    }
    let transfer_lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(directory.join(DOWNLOAD_LOCK_FILE))?;
    identity(&transfer_lock)?;
    transfer_lock.try_lock().map_err(|_| {
        anyhow::anyhow!("Передача этого файла ещё выполняется. Повтори после её завершения")
    })?;
    let file = fs::OpenOptions::new()
        .read(true)
        .access_mode(GENERIC_READ.0 | DELETE.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(root.join(&copy.relative))?;
    ensure!(
        identity(&file)? == copy.identity,
        "Файл изменился после подсчёта. Обнови список перед удалением"
    );
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // Delete the exact opened file, without resolving its path a second time.
    // This handle denies concurrent write access and remains alive for the call.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            &disposition as *const _ as *const _,
            std::mem::size_of_val(&disposition) as u32,
        )
    }?;
    drop(file);
    drop(transfer_lock);
    Ok(())
}
