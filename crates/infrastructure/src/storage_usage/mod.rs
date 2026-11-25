//! Inventory portable data and manage the local copies of received files.

use anyhow::{Context, Result, ensure};
use campfire_domain::chat::valid_id;
use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
pub use workspace::Workspace;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support;
mod workspace;

const MAX_ENTRIES: usize = 100_000;
const MAX_COPIES: usize = 5_000;

/// Per-attachment lock shared by download writers and removal of local copies.
pub const DOWNLOAD_LOCK_FILE: &str = ".download.lock";

#[derive(Clone, Copy, Default)]
struct Category {
    bytes: u64,
    files: u64,
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::{FileIdentity, identity, open_copy, remove_verified_copy};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::{FileIdentity, identity, open_copy, remove_verified_copy};

#[derive(Clone)]
struct LocalCopy {
    relative: PathBuf,
    attachment_id: String,
    name: String,
    identity: FileIdentity,
}
impl LocalCopy {
    fn is_partial(&self) -> bool {
        is_partial_name(&self.name)
    }
    fn size(&self) -> u64 {
        self.identity.size
    }
}

struct Usage {
    categories: [Category; 4],
    copies: Vec<LocalCopy>,
    skipped: u64,
    incomplete: bool,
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
        && valid_id(id)
        && (name.starts_with("file_") || is_partial_name(name)))
    .then(|| (id.into(), name.into()))
}

fn ordinary_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir() && !crate::platform_files::is_redirected(&metadata),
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
            if crate::platform_files::is_redirected(&metadata) {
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
