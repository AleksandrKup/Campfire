use super::Catalog;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::Path,
};

const BASELINE_FILE: &str = "dependency-notices-baseline.json";
const MAX_BASELINE_BYTES: u64 = 512 * 1024;

fn publish_initial_baseline(
    settings: &Path,
    bytes: &[u8],
    before_publish: impl FnOnce() -> Result<()>,
) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{
            Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS},
            Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW},
        },
        core::{HRESULT, PCWSTR},
    };

    let settings = fs::canonicalize(settings).context("Не удалось открыть каталог настроек")?;
    let path = settings.join(BASELINE_FILE);
    let temporary = settings.join(format!(
        ".dependency-notices-{}.tmp",
        crate::networking::room::random_id()
    ));
    let result = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        before_publish()?;
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<u16>>()
        };
        let source = wide(&temporary);
        let destination = wide(&path);
        // Without REPLACE_EXISTING, another writer's complete baseline wins.
        // Both buffers are NUL-terminated and remain alive during this call.
        match unsafe {
            MoveFileExW(
                PCWSTR(source.as_ptr()),
                PCWSTR(destination.as_ptr()),
                MOVEFILE_WRITE_THROUGH,
            )
        } {
            Ok(()) => Ok(()),
            Err(error)
                if [ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]
                    .iter()
                    .any(|code| error.code() == HRESULT::from_win32(code.0)) =>
            {
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    })();
    let _ = fs::remove_file(&temporary);
    result
}

#[derive(Clone, Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    packages: Vec<PackageFingerprint>,
}

#[derive(Clone, Serialize, Deserialize)]
struct PackageFingerprint {
    name: String,
    version: String,
    notices_sha256: String,
}

impl Snapshot {
    fn from_catalog(catalog: &Catalog) -> Self {
        let packages = catalog
            .packages
            .iter()
            .map(|package| {
                let mut notices: Vec<_> = package
                    .notices
                    .iter()
                    .map(|notice| {
                        (
                            &notice.kind,
                            &notice.path,
                            &notice.sha256,
                            &notice.origin_url,
                        )
                    })
                    .collect();
                notices.sort_unstable();
                let mut authors = package.declared_authors.clone();
                authors.sort_unstable();
                let mut references: Vec<_> = package
                    .reference_license_ids
                    .iter()
                    .map(|identifier| {
                        let document = catalog
                            .reference_licenses
                            .iter()
                            .find(|document| &document.identifier == identifier);
                        (
                            identifier,
                            document.map(|document| (&document.text, &document.origin_url)),
                        )
                    })
                    .collect();
                references.sort_unstable();
                let metadata = serde_json::to_vec(&(
                    &package.license_expression,
                    authors,
                    notices,
                    references,
                ))
                .expect("Serializable notice metadata");
                PackageFingerprint {
                    name: package.name.clone(),
                    version: package.version.clone(),
                    notices_sha256: format!("{:x}", Sha256::digest(metadata)),
                }
            })
            .collect();
        Self {
            version: 1,
            packages,
        }
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "Неподдерживаемая версия списка зависимостей"
        );
        ensure!(
            self.packages.len() <= 10_000,
            "Слишком большой список зависимостей"
        );
        let mut identities = std::collections::HashSet::new();
        for package in &self.packages {
            ensure!(
                !package.name.is_empty()
                    && package.name.len() <= 256
                    && !package.version.is_empty()
                    && package.version.len() <= 128,
                "Некорректное имя зависимости"
            );
            ensure!(
                package.notices_sha256.len() == 64
                    && package
                        .notices_sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit()),
                "Некорректный хеш уведомлений"
            );
            ensure!(
                identities.insert((&package.name, &package.version)),
                "Повтор зависимости в списке"
            );
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ChangeKind {
    Added,
    Removed,
    NoticesChanged,
}

struct Change {
    name: String,
    version: String,
    kind: ChangeKind,
}

fn compare(previous: &Snapshot, current: &Snapshot) -> Vec<Change> {
    let index = |snapshot: &Snapshot| {
        snapshot
            .packages
            .iter()
            .map(|package| {
                (
                    (package.name.clone(), package.version.clone()),
                    package.notices_sha256.clone(),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let previous = index(previous);
    let current = index(current);
    let mut changes = Vec::new();
    for ((name, version), hash) in &current {
        let kind = match previous.get(&(name.clone(), version.clone())) {
            None => ChangeKind::Added,
            Some(previous) if previous != hash => ChangeKind::NoticesChanged,
            _ => continue,
        };
        changes.push(Change {
            name: name.clone(),
            version: version.clone(),
            kind,
        });
    }
    for (name, version) in previous.keys().filter(|key| !current.contains_key(*key)) {
        changes.push(Change {
            name: name.clone(),
            version: version.clone(),
            kind: ChangeKind::Removed,
        });
    }
    changes.sort_by(|left, right| (&left.name, &left.version).cmp(&(&right.name, &right.version)));
    changes
}

pub(super) struct CatalogChanges {
    current: Snapshot,
    changes: Vec<Change>,
    baseline_hash: Option<[u8; 32]>,
    error: Option<String>,
}

impl CatalogChanges {
    pub(super) fn load(settings: &Path) -> Self {
        Self::load_snapshot(settings, Snapshot::from_catalog(&super::CATALOG))
    }

    fn load_snapshot(settings: &Path, current: Snapshot) -> Self {
        let mut state = Self {
            current,
            changes: Vec::new(),
            baseline_hash: None,
            error: None,
        };
        if let Err(error) = state.load_baseline(settings) {
            state.error = Some(format!(
                "Сравнение лицензий недоступно: {error:#}. Сохранённый файл не изменён."
            ));
        }
        state
    }

    fn read_baseline(settings: &Path) -> Result<Vec<u8>> {
        let file = fs::File::open(settings.join(BASELINE_FILE))?;
        let mut bytes = Vec::new();
        file.take(MAX_BASELINE_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_BASELINE_BYTES,
            "Сохранённый список зависимостей слишком большой"
        );
        Ok(bytes)
    }

    fn load_baseline(&mut self, settings: &Path) -> Result<()> {
        let bytes = match Self::read_baseline(settings) {
            Ok(bytes) => bytes,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
            {
                let bytes = serde_json::to_vec_pretty(&self.current)?;
                publish_initial_baseline(settings, &bytes, || Ok(()))?;
                Self::read_baseline(settings)?
            }
            Err(error) => return Err(error),
        };
        let previous: Snapshot = serde_json::from_slice(&bytes)
            .context("Не удалось прочитать сохранённый список зависимостей")?;
        previous.validate()?;
        self.changes = compare(&previous, &self.current);
        self.baseline_hash = Some(Sha256::digest(bytes).into());
        Ok(())
    }

    pub(super) fn notification(&self) -> Option<String> {
        self.error.clone().or_else(|| (!self.changes.is_empty()).then(|| {
            format!("Изменились зависимости или лицензии ({}). Подробности — в настройках приложения, в разделе лицензий.", self.changes.len())
        }))
    }

    fn acknowledge(&mut self, settings: &Path) -> Result<()> {
        ensure!(
            self.error.is_none(),
            "Сохранённый список недоступен для обновления"
        );
        let bytes = Self::read_baseline(settings)?;
        let hash: [u8; 32] = Sha256::digest(bytes).into();
        ensure!(
            Some(hash) == self.baseline_hash,
            "Список изменён другим процессом. Перезапусти приложение перед подтверждением"
        );
        let bytes = serde_json::to_vec_pretty(&self.current)?;
        crate::storage::write_atomically(&settings.join(BASELINE_FILE), &bytes)?;
        self.baseline_hash = Some(Sha256::digest(bytes).into());
        self.changes.clear();
        Ok(())
    }

    pub(super) fn draw(&mut self, interface: &mut egui::Ui, settings: &Path) -> Result<()> {
        if let Some(error) = &self.error {
            interface.label(error);
        } else if !self.changes.is_empty() {
            interface.strong("Изменения с последнего подтверждения");
            egui::ScrollArea::vertical()
                .id_salt("dependency_changes")
                .max_height(150.0)
                .show(interface, |interface| {
                    for change in &self.changes {
                        let action = match change.kind {
                            ChangeKind::Added => "Добавлена",
                            ChangeKind::Removed => "Удалена",
                            ChangeKind::NoticesChanged => "Изменены лицензия или уведомления",
                        };
                        interface.label(format!("{action}: {} {}", change.name, change.version));
                    }
                });
            interface.label("Смена версии показана как удаление прежней и добавление новой. Это справка об изменениях, без оценки юридической совместимости.");
            if interface
                .button("Отметить изменения просмотренными")
                .clicked()
            {
                self.acknowledge(settings)?;
            }
            interface.separator();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!(
                    "license-changes-{}",
                    crate::networking::room::random_id()
                ));
            fs::create_dir_all(&directory).unwrap();
            Self(directory)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn snapshot(packages: &[(&str, &str, u8)]) -> Snapshot {
        Snapshot {
            version: 1,
            packages: packages
                .iter()
                .map(|(name, version, hash)| PackageFingerprint {
                    name: (*name).into(),
                    version: (*version).into(),
                    notices_sha256: format!("{:064x}", hash),
                })
                .collect(),
        }
    }

    #[test]
    fn first_license_baseline_is_published_in_a_long_settings_path() -> Result<()> {
        use std::os::windows::ffi::OsStrExt;

        let fixture = Fixture::new();
        let prefix_length = fixture.0.as_os_str().encode_wide().count() + 1;
        let settings = fixture
            .0
            .join("x".repeat(245_usize.saturating_sub(prefix_length).max(1)));
        fs::create_dir_all(&settings)?;
        let target = settings.join(BASELINE_FILE);
        assert!(target.as_os_str().encode_wide().count() > 260);

        let snapshot = snapshot(&[("alpha", "1", 1)]);
        let state = CatalogChanges::load_snapshot(&settings, snapshot);
        let notification = state.notification();
        assert!(notification.is_none(), "{notification:?}");
        assert!(target.is_file());
        Ok(())
    }

    #[test]
    fn interrupted_initial_publication_can_retry_and_preserves_a_competing_baseline() {
        let fixture = Fixture::new();
        let current = snapshot(&[("alpha", "1", 1)]);
        let bytes = serde_json::to_vec(&current).unwrap();
        let path = fixture.0.join(BASELINE_FILE);
        assert!(
            publish_initial_baseline(&fixture.0, &bytes, || {
                assert!(!path.exists());
                anyhow::bail!("injected interruption before publication")
            })
            .is_err()
        );
        assert!(!path.exists());
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);
        // A hard termination may leave only the unpublished temporary file.
        let orphan = fixture.0.join(".dependency-notices-interrupted.tmp");
        fs::write(&orphan, b"{partial").unwrap();
        let recovered = CatalogChanges::load_snapshot(&fixture.0, current.clone());
        assert!(recovered.error.is_none());
        assert!(recovered.notification().is_none());
        assert_eq!(fs::read(&orphan).unwrap(), b"{partial");

        fs::remove_file(&path).unwrap();
        let previous = serde_json::to_vec(&snapshot(&[("alpha", "0", 2)])).unwrap();
        publish_initial_baseline(&fixture.0, &bytes, || {
            fs::write(&path, &previous)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), previous);
        let restored = CatalogChanges::load_snapshot(&fixture.0, current);
        assert!(restored.error.is_none());
        assert_eq!(restored.changes.len(), 2);
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);
    }

    #[test]
    fn first_launch_is_quiet_and_unacknowledged_changes_survive_restarts() {
        let fixture = Fixture::new();
        let previous = snapshot(&[("alpha", "1", 1), ("beta", "1", 2)]);
        let current = snapshot(&[("alpha", "1", 3), ("beta", "2", 2)]);
        let first = CatalogChanges::load_snapshot(&fixture.0, previous);
        assert!(first.notification().is_none());
        for _ in 0..2 {
            let restored = CatalogChanges::load_snapshot(&fixture.0, current.clone());
            assert!(restored.error.is_none());
            assert_eq!(restored.changes.len(), 3);
            assert_eq!(restored.changes[0].kind, ChangeKind::NoticesChanged);
            assert_eq!(restored.changes[1].kind, ChangeKind::Removed);
            assert_eq!(restored.changes[2].kind, ChangeKind::Added);
            assert!(restored.notification().is_some());
        }
        let mut acknowledged = CatalogChanges::load_snapshot(&fixture.0, current.clone());
        acknowledged.acknowledge(&fixture.0).unwrap();
        assert!(acknowledged.notification().is_none());
        assert!(
            CatalogChanges::load_snapshot(&fixture.0, current)
                .notification()
                .is_none()
        );
    }

    #[test]
    fn unknown_corrupt_oversized_or_replaced_baselines_are_never_overwritten() {
        let fixture = Fixture::new();
        let current = snapshot(&[("alpha", "1", 1)]);
        let path = fixture.0.join(BASELINE_FILE);
        let future = serde_json::to_vec(&Snapshot {
            version: 2,
            ..current.clone()
        })
        .unwrap();
        for bytes in [
            b"invalid".to_vec(),
            future.clone(),
            vec![b' '; MAX_BASELINE_BYTES as usize + 1],
        ] {
            fs::write(&path, &bytes).unwrap();
            let mut state = CatalogChanges::load_snapshot(&fixture.0, current.clone());
            assert!(state.error.is_some());
            assert!(state.acknowledge(&fixture.0).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        fs::remove_file(&path).unwrap();
        let mut state = CatalogChanges::load_snapshot(&fixture.0, current);
        fs::write(&path, &future).unwrap();
        assert!(state.acknowledge(&fixture.0).is_err());
        assert_eq!(fs::read(&path).unwrap(), future);
    }

    #[test]
    fn fingerprint_detects_declarations_authors_and_reference_text_changes() {
        let mut catalog: Catalog = serde_json::from_str(super::super::EMBEDDED).unwrap();
        let original = Snapshot::from_catalog(&catalog);
        catalog.packages[0].license_expression = Some("Changed declaration".into());
        let changed = compare(&original, &Snapshot::from_catalog(&catalog));
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].kind, ChangeKind::NoticesChanged);
        let original = Snapshot::from_catalog(&catalog);
        catalog.packages[0]
            .declared_authors
            .push("Additional author".into());
        assert_eq!(
            compare(&original, &Snapshot::from_catalog(&catalog)).len(),
            1
        );
        let original = Snapshot::from_catalog(&catalog);
        let identifier = &catalog.reference_licenses[0].identifier;
        let expected = catalog
            .packages
            .iter()
            .filter(|package| package.reference_license_ids.contains(identifier))
            .count();
        assert!(expected > 0);
        catalog.reference_licenses[0]
            .text
            .push_str("\nChanged reference text");
        assert_eq!(
            compare(&original, &Snapshot::from_catalog(&catalog)).len(),
            expected
        );
    }
}
