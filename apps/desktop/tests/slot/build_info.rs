pub(crate) const MANIFEST: &str = include_str!(concat!(env!("OUT_DIR"), "/build-manifest.json"));

mod tests {
    use super::MANIFEST;
    use campfire_application::build_information::Report;
    use campfire_infrastructure::reports::{ReportExport, build_information};
    use std::fs;
    #[test]
    fn embedded_inventory_is_sanitized_and_exports_inside_own_profile() {
        let manifest: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
        let information = build_information(MANIFEST);
        assert_eq!(manifest["schema_version"], 1);
        assert_eq!(manifest["cargo_lock_sha256"].as_str().unwrap().len(), 64);
        assert_eq!(
            information.revision.as_deref(),
            manifest["git_revision"].as_str()
        );
        assert_eq!(information.target, manifest["target"].as_str().unwrap());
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
        assert_eq!(information.packages.len(), packages.len());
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
        let root = campfire_infrastructure::storage::test_fixture_root().join(format!(
            "build-info-{}",
            campfire_infrastructure::random_id()
        ));
        let settings = root.join("DataCampfire/Settings");
        let exporter = ReportExport::bundled(settings.clone(), MANIFEST);
        let first = exporter.save(Report::BuildInformation).unwrap();
        let second = exporter.save(Report::BuildInformation).unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with(settings.join("Diagnostics")));
        assert_eq!(fs::read_to_string(first).unwrap(), MANIFEST);
        assert_eq!(fs::read_to_string(second).unwrap(), MANIFEST);
        fs::remove_dir_all(root).unwrap();
    }
}
