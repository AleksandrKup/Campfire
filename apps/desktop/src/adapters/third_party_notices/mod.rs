use anyhow::{Context, Result};
use eframe::egui;
use serde::Deserialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::LazyLock,
};

#[cfg(windows)]
const EMBEDDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/licenses/third-party.json"
));
#[cfg(target_os = "linux")]
const EMBEDDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/licenses/third-party-linux.json"
));
mod changes;
static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(EMBEDDED).expect("Invalid bundled third-party notices"));

#[derive(Deserialize)]
struct Catalog {
    packages: Vec<Package>,
    texts: Vec<Document>,
    reference_licenses: Vec<ReferenceLicense>,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    license_expression: Option<String>,
    declared_authors: Vec<String>,
    notices: Vec<Notice>,
    reference_license_ids: Vec<String>,
}
#[derive(Deserialize)]
struct Notice {
    path: String,
    sha256: String,
    kind: String,
    origin_url: Option<String>,
}
#[derive(Deserialize)]
struct Document {
    sha256: String,
    text: String,
}
#[derive(Deserialize)]
struct ReferenceLicense {
    identifier: String,
    origin_url: String,
    text: String,
}

pub struct NoticeBrowser {
    query: String,
    selected: Option<usize>,
    changes: changes::CatalogChanges,
}

fn draw_document(interface: &mut egui::Ui, identifier: impl egui::AsIdSalt, text: &str) {
    egui::ScrollArea::vertical()
        .id_salt(identifier)
        .max_height(240.0)
        .show(interface, |interface| {
            let mut readonly = text;
            interface.add(
                egui::TextEdit::multiline(&mut readonly)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(12),
            );
        });
}

impl NoticeBrowser {
    pub fn load(settings: &Path) -> Self {
        Self {
            query: String::new(),
            selected: None,
            changes: changes::CatalogChanges::load(settings),
        }
    }

    pub fn notification(&self) -> Option<String> {
        self.changes.notification()
    }

    pub fn draw(&mut self, interface: &mut egui::Ui, settings: &Path) -> Result<Option<PathBuf>> {
        self.changes.draw(interface, settings)?;
        interface.label(format!(
            "{} зависимостей Windows: библиотеки, инструменты сборки и тестов.",
            CATALOG.packages.len()
        ));
        interface.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Библиотека или лицензия")
                .desired_width(f32::INFINITY),
        );
        let query = self.query.trim().to_lowercase();
        egui::ScrollArea::vertical()
            .id_salt("license_packages")
            .max_height(180.0)
            .show(interface, |interface| {
                for (index, package) in CATALOG.packages.iter().enumerate() {
                    if !package.name.to_lowercase().contains(&query)
                        && !package
                            .license_expression
                            .as_deref()
                            .unwrap_or_default()
                            .to_lowercase()
                            .contains(&query)
                    {
                        continue;
                    }
                    if interface
                        .selectable_label(
                            self.selected == Some(index),
                            format!(
                                "{} {} · {}",
                                package.name,
                                package.version,
                                package
                                    .license_expression
                                    .as_deref()
                                    .unwrap_or("лицензия в файле")
                            ),
                        )
                        .clicked()
                    {
                        self.selected = Some(index);
                    }
                }
            });
        if let Some(package) = self.selected.and_then(|index| CATALOG.packages.get(index)) {
            interface.separator();
            interface.strong(format!("{} {}", package.name, package.version));
            if !package.declared_authors.is_empty() {
                interface.label(format!(
                    "Авторы по Cargo.toml: {}",
                    package.declared_authors.join(", ")
                ));
            }
            for notice in &package.notices {
                let location = if notice.kind == "upstream" {
                    "Репозиторий автора"
                } else {
                    "Опубликованный пакет"
                };
                interface.collapsing(format!("{location}: {}", notice.path), |interface| {
                    if let Some(url) = &notice.origin_url {
                        interface.label(url);
                    }
                    if let Some(document) = CATALOG
                        .texts
                        .iter()
                        .find(|document| document.sha256 == notice.sha256)
                    {
                        draw_document(
                            interface,
                            (&package.name, &package.version, &notice.sha256),
                            &document.text,
                        );
                    }
                });
            }
            for identifier in &package.reference_license_ids {
                if let Some(document) = CATALOG
                    .reference_licenses
                    .iter()
                    .find(|document| &document.identifier == identifier)
                {
                    interface.collapsing(format!("Справочный текст {identifier} · SPDX"), |interface| {
                        interface.label("Справочный текст может содержать незаполненные поля авторского уведомления.");
                        interface.label(&document.origin_url);
                        draw_document(interface, (&package.name, identifier), &document.text);
                    });
                }
            }
        }
        if interface
            .button("Сохранить полный каталог лицензий")
            .clicked()
        {
            return save(settings).map(Some);
        }
        Ok(None)
    }
}

fn save(settings: &Path) -> Result<PathBuf> {
    let directory = settings.join("Diagnostics");
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!(
        "campfire-licenses-{}.json",
        crate::identifiers::random_id()
    ));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    let result = file
        .write_all(EMBEDDED.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = result {
        fs::remove_file(&path).context("Не удалось убрать незавершённый каталог лицензий")?;
        return Err(error.into());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_notices_cover_nested_fonts_opus_and_preserve_reference_origin_on_export() {
        let fonts = CATALOG
            .packages
            .iter()
            .find(|package| package.name == "epaint_default_fonts")
            .unwrap();
        assert!(
            fonts
                .notices
                .iter()
                .any(|notice| notice.path.ends_with("OFL.txt"))
        );
        assert!(
            fonts
                .notices
                .iter()
                .any(|notice| notice.path.ends_with("UFL.txt"))
        );
        let opus = CATALOG
            .packages
            .iter()
            .find(|package| package.name == "opus-codec")
            .unwrap();
        assert!(
            opus.notices
                .iter()
                .any(|notice| notice.path == "opus/COPYING")
        );
        let reference_package = if cfg!(windows) {
            "mslnk"
        } else {
            "ebml-iterable-specification"
        };
        let shortcut = CATALOG
            .packages
            .iter()
            .find(|package| package.name == reference_package)
            .unwrap();
        assert!(shortcut.notices.is_empty());
        assert!(
            shortcut
                .reference_license_ids
                .iter()
                .any(|identifier| identifier == "MIT")
        );
        let root = crate::storage::test_fixture_root()
            .join(format!("notices-{}", crate::identifiers::random_id()));
        let settings = root.join("DataCampfire/Settings");
        let first = save(&settings).unwrap();
        let second = save(&settings).unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with(settings.join("Diagnostics")));
        assert_eq!(fs::read_to_string(first).unwrap(), EMBEDDED);
        assert_eq!(fs::read_to_string(second).unwrap(), EMBEDDED);
        fs::remove_dir_all(root).unwrap();
    }
}
