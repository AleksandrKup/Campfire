use std::{fs::Metadata, io, path::Path};

#[cfg(windows)]
pub fn open_directory(path: &Path) -> io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(path)
        .spawn()?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn open_directory(path: &Path) -> io::Result<()> {
    let result = std::process::Command::new("xdg-open").arg(path).status()?;
    if result.success() {
        Ok(())
    } else {
        Err(io::Error::other("could not open the directory"))
    }
}

#[cfg(windows)]
pub fn is_redirected(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

#[cfg(target_os = "linux")]
pub fn is_redirected(metadata: &Metadata) -> bool {
    metadata.is_symlink()
}

#[cfg(windows)]
pub fn publish_new_file(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{
            Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS},
            Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW},
        },
        core::{HRESULT, PCWSTR},
    };

    let source: Vec<_> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<_> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| {
        if [ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]
            .iter()
            .any(|code| error.code() == HRESULT::from_win32(code.0))
        {
            io::Error::new(io::ErrorKind::AlreadyExists, error)
        } else {
            error.into()
        }
    })
}

#[cfg(target_os = "linux")]
pub fn publish_new_file(source: &Path, destination: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE).map_err(Into::into)
}
