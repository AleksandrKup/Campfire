use crate::localization::tr;
use anyhow::{Context, Result};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/build-manifest.json"));

pub fn save(settings: &Path) -> Result<PathBuf> {
    let directory = settings.join("Diagnostics");
    fs::create_dir_all(&directory).context("Не удалось создать папку диагностики")?;
    let path = directory.join(format!(
        "campfire-build-{}.json",
        crate::identifiers::random_id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let result = file
        .write_all(MANIFEST.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = result {
        fs::remove_file(&path).context("Не удалось убрать незавершённый отчёт о сборке")?;
        return Err(error.into());
    }
    Ok(path)
}

pub fn draw(interface: &mut eframe::egui::Ui, settings: &Path) -> Result<Option<PathBuf>> {
    static PARSED: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    // This JSON is generated and embedded by our build script, never read
    // from the profile or network. Parse the inventory once per process.
    let manifest = PARSED.get_or_init(|| {
        serde_json::from_str(MANIFEST).expect("Build script generated invalid provenance JSON")
    });
    let text = |field: &str| manifest[field].as_str().unwrap_or(tr!(unknown));
    interface.label(format!("Campfire {}", text("version")));
    interface.label(tr!(commit, text("git_revision")));
    match manifest["modified_checkout"].as_bool() {
        Some(true) => {
            interface.label(tr!(tracked_git_files_were_modified_at_build_time));
        }
        None => {
            interface.label(tr!(the_state_of_tracked_git_files_is_unknown));
        }
        Some(false) => {}
    }
    interface.label(text("rustc"));
    interface.label(tr!(platform, text("target"), text("profile")));
    interface.collapsing(tr!(build_dependencies), |interface| {
        interface.label(tr!(cargo_lock_also_lists_build_and_test_tools_and));
        eframe::egui::ScrollArea::vertical()
            .max_height(220.0)
            .show(interface, |interface| {
                if let Some(packages) = manifest["packages"].as_array() {
                    for package in packages {
                        interface.label(format!(
                            "{} {}",
                            package["name"].as_str().unwrap_or("?"),
                            package["version"].as_str().unwrap_or("?")
                        ));
                    }
                }
            });
    });
    if interface.button(tr!(save_build_information)).clicked() {
        return save(settings).map(Some);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_inventory_is_sanitized_and_exports_inside_own_profile() {
        let manifest: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(manifest["schema_version"], 1);
        assert_eq!(manifest["cargo_lock_sha256"].as_str().unwrap().len(), 64);
        use sha2::{Digest, Sha256};
        assert_eq!(
            manifest["cargo_lock_sha256"],
            format!(
                "{:x}",
                Sha256::digest(include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../Cargo.lock"
                )))
            )
        );
        let packages = manifest["packages"].as_array().unwrap();
        assert_eq!(
            packages.len(),
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
                .lines()
                .filter(|line| *line == "[[package]]")
                .count()
        );
        assert!(packages.iter().any(|package| package["name"] == "iroh"));
        for package in packages {
            assert_eq!(package.as_object().unwrap().len(), 4);
            assert!(!package.to_string().contains("https://"));
            assert!(!package.to_string().contains("registry+"));
        }
        let root = crate::storage::test_fixture_root()
            .join(format!("build-info-{}", crate::identifiers::random_id()));
        let settings = root.join("DataCampfire/Settings");
        let first = save(&settings).unwrap();
        let second = save(&settings).unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with(settings.join("Diagnostics")));
        assert_eq!(fs::read_to_string(first).unwrap(), MANIFEST);
        assert_eq!(fs::read_to_string(second).unwrap(), MANIFEST);
        fs::remove_dir_all(root).unwrap();
    }
}
