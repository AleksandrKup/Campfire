#[cfg(test)]
use anyhow::Result;
#[cfg(test)]
use campfire_application::build_information::Report;
use campfire_application::build_information::{BuildInformation, BuildPackage};
use serde::Deserialize;
#[cfg(test)]
use std::{fs, path::Path};
use std::{path::PathBuf, sync::LazyLock};

pub const MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/build-manifest.json"));

#[derive(Deserialize)]
struct EmbeddedManifest {
    version: String,
    git_revision: Option<String>,
    modified_checkout: Option<bool>,
    rustc: String,
    target: String,
    profile: String,
    packages: Vec<EmbeddedPackage>,
}

#[derive(Deserialize)]
struct EmbeddedPackage {
    name: String,
    version: String,
}

pub(crate) fn information() -> &'static BuildInformation {
    static INFORMATION: LazyLock<BuildInformation> = LazyLock::new(|| {
        // This manifest is generated and embedded by the build script.
        let manifest: EmbeddedManifest = serde_json::from_str(MANIFEST)
            .expect("build script emitted an invalid provenance manifest");
        BuildInformation {
            version: manifest.version,
            revision: manifest.git_revision,
            modified_checkout: manifest.modified_checkout,
            compiler: manifest.rustc,
            target: manifest.target,
            profile: manifest.profile,
            packages: manifest
                .packages
                .into_iter()
                .map(|package| BuildPackage {
                    name: package.name,
                    version: package.version,
                })
                .collect(),
        }
    });
    &INFORMATION
}

pub(crate) fn report_exporter(settings: PathBuf) -> campfire_infrastructure::reports::ReportExport {
    campfire_infrastructure::reports::ReportExport::new(
        settings,
        MANIFEST,
        crate::third_party_notices::EMBEDDED,
    )
}

#[cfg(test)]
pub(crate) fn save(settings: &Path, report: Report) -> Result<PathBuf> {
    report_exporter(settings.to_owned()).save(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_inventory_is_sanitized_and_exports_inside_own_profile() {
        let manifest: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(manifest["schema_version"], 1);
        assert_eq!(manifest["cargo_lock_sha256"].as_str().unwrap().len(), 64);
        assert_eq!(
            information().revision.as_deref(),
            manifest["git_revision"].as_str()
        );
        assert_eq!(information().target, manifest["target"].as_str().unwrap());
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
        assert_eq!(information().packages.len(), packages.len());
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
        let first = save(&settings, Report::BuildInformation).unwrap();
        let second = save(&settings, Report::BuildInformation).unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with(settings.join("Diagnostics")));
        assert_eq!(fs::read_to_string(first).unwrap(), MANIFEST);
        assert_eq!(fs::read_to_string(second).unwrap(), MANIFEST);
        fs::remove_dir_all(root).unwrap();
    }
}
