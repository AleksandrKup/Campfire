use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};
#[cfg(windows)]
use std::{
    fs::File,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{GENERIC_READ, HANDLE},
    Storage::FileSystem::*,
};

const MAX_ENTRIES: usize = 100_000;
const MAX_COPIES: usize = 5_000;

#[derive(Clone, Copy, Default)]
pub(crate) struct Category {
    pub bytes: u64,
    pub files: u64,
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::{FileIdentity, identity, open_copy, remove_verified_copy};

#[cfg(windows)]
#[derive(Clone, PartialEq, Eq)]
struct FileIdentity {
    volume: u32,
    index: u64,
    created: u64,
    modified: u64,
    size: u64,
}

#[cfg(windows)]
fn identity(file: &File) -> Result<FileIdentity> {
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

#[derive(Clone)]
pub(crate) struct LocalCopy {
    relative: PathBuf,
    pub attachment_id: String,
    pub name: String,
    identity: FileIdentity,
}
impl LocalCopy {
    pub fn is_partial(&self) -> bool {
        is_partial_name(&self.name)
    }
    pub fn label(&self) -> String {
        if self.is_partial() {
            format!(
                "Незавершённая загрузка ({})",
                self.attachment_id.chars().take(8).collect::<String>()
            )
        } else {
            self.name.clone()
        }
    }
    pub fn size(&self) -> u64 {
        self.identity.size
    }
}

pub(crate) struct Usage {
    pub categories: [Category; 4],
    pub copies: Vec<LocalCopy>,
    pub skipped: u64,
    pub incomplete: bool,
}

fn is_partial_name(name: &str) -> bool {
    name.strip_prefix(".download-v1-")
        .and_then(|name| name.strip_suffix(".part"))
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn copy_components(relative: &Path) -> Option<(String, String)> {
    let components: Vec<_> = relative.components().collect();
    let [
        Component::Normal(files),
        Component::Normal(received),
        Component::Normal(id),
        Component::Normal(name),
    ] = components.as_slice()
    else {
        return None;
    };
    let (id, name) = (id.to_str()?, name.to_str()?);
    (*files == "Files"
        && *received == "Received"
        && crate::identifiers::valid_id(id)
        && (name.starts_with("file_") || is_partial_name(name)))
    .then(|| (id.into(), name.into()))
}

#[cfg(windows)]
fn open_copy(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

fn ordinary_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir() && !campfire_infrastructure::platform_files::is_redirected(&metadata),
        "Папка данных недоступна или является ссылкой"
    );
    Ok(())
}

fn scan(root: &Path, cancelled: &AtomicBool) -> Result<Usage> {
    ordinary_directory(root)?;
    let mut usage = Usage {
        categories: [Category::default(); 4],
        copies: Vec::new(),
        skipped: 0,
        incomplete: false,
    };
    let mut pending = vec![root.to_path_buf()];
    let mut entries = 0;
    'walk: while let Some(directory) = pending.pop() {
        ensure!(!cancelled.load(Ordering::Relaxed), "Подсчёт отменён");
        let children = match fs::read_dir(directory) {
            Ok(children) => children,
            Err(_) => {
                usage.skipped += 1;
                continue;
            }
        };
        for child in children {
            ensure!(!cancelled.load(Ordering::Relaxed), "Подсчёт отменён");
            entries += 1;
            if entries > MAX_ENTRIES {
                usage.incomplete = true;
                break 'walk;
            }
            let child = match child {
                Ok(child) => child,
                Err(_) => {
                    usage.skipped += 1;
                    continue;
                }
            };
            let path = child.path();
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(_) => {
                    usage.skipped += 1;
                    continue;
                }
            };
            if campfire_infrastructure::platform_files::is_redirected(&metadata) {
                usage.skipped += 1;
                continue;
            }
            if metadata.is_dir() {
                pending.push(path);
                continue;
            }
            if !metadata.is_file() {
                usage.skipped += 1;
                continue;
            }
            let relative = path.strip_prefix(root)?;
            let category = match relative.components().next() {
                Some(Component::Normal(name)) if name == "Chats" => 0,
                Some(Component::Normal(name)) if name == "Files" => 1,
                Some(Component::Normal(name)) if name == "Settings" => 2,
                _ => 3,
            };
            usage.categories[category].bytes = usage.categories[category]
                .bytes
                .saturating_add(metadata.len());
            usage.categories[category].files += 1;
            if let Some((attachment_id, name)) = copy_components(relative) {
                if usage.copies.len() == MAX_COPIES {
                    usage.incomplete = true;
                    continue;
                }
                let captured = open_copy(&path)
                    .map_err(anyhow::Error::from)
                    .and_then(|file| identity(&file));
                match captured {
                    Ok(identity) => usage.copies.push(LocalCopy {
                        relative: relative.to_path_buf(),
                        attachment_id,
                        name,
                        identity,
                    }),
                    Err(_) => usage.skipped += 1,
                }
            }
        }
    }
    usage.copies.sort_by(|left, right| {
        right
            .size()
            .cmp(&left.size())
            .then_with(|| left.relative.cmp(&right.relative))
    });
    Ok(usage)
}

fn remove_copy(root: &Path, copy: &LocalCopy) -> Result<()> {
    let (id, name) = copy_components(&copy.relative).context("Неверный путь скачанной копии")?;
    ensure!(
        id == copy.attachment_id && name == copy.name,
        "Описание копии изменилось"
    );
    remove_verified_copy(root, copy, &id, &name)
}

#[cfg(windows)]
fn remove_verified_copy(root: &Path, copy: &LocalCopy, id: &str, _name: &str) -> Result<()> {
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
        .open(directory.join(crate::networking::files::DOWNLOAD_LOCK_FILE))?;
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

pub(crate) enum Event {
    Scanned(Box<Usage>),
    Removed {
        attachment_id: String,
        path: PathBuf,
        bytes: u64,
    },
    Failed(String),
}
enum Operation {
    Scan,
    Remove(LocalCopy),
}
pub(crate) struct Job {
    cancelled: Arc<AtomicBool>,
    events: mpsc::Receiver<Event>,
    worker: Option<JoinHandle<()>>,
}
impl Job {
    pub fn scan(root: PathBuf) -> Result<Self> {
        Self::start(root, Operation::Scan)
    }
    pub fn remove(root: PathBuf, copy: LocalCopy) -> Result<Self> {
        Self::start(root, Operation::Remove(copy))
    }
    fn start(root: PathBuf, operation: Operation) -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopping = cancelled.clone();
        let (sender, events) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("campfire-storage".into())
            .spawn(move || {
                let result = match operation {
                    Operation::Scan => {
                        scan(&root, &stopping).map(|usage| Event::Scanned(Box::new(usage)))
                    }
                    Operation::Remove(copy) => remove_copy(&root, &copy).map(|()| Event::Removed {
                        path: root.join(&copy.relative),
                        attachment_id: copy.attachment_id,
                        bytes: copy.identity.size,
                    }),
                };
                let _ = sender.send(
                    result
                        .unwrap_or_else(|error| Event::Failed(format!("Папка данных: {error:#}"))),
                );
            })?;
        Ok(Self {
            cancelled,
            events,
            worker: Some(worker),
        })
    }
    pub fn poll(&self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Event::Failed("Работа с папкой данных прервана".into()))
            }
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
