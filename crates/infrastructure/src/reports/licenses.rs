//! Adapter for bundled third-party notices.

use campfire_application::license_notices::Catalog;
use std::sync::LazyLock;

#[cfg(windows)]
pub(super) const EMBEDDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/licenses/third-party.json"
));
#[cfg(target_os = "linux")]
pub(super) const EMBEDDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/licenses/third-party-linux.json"
));
/// Catalog validated during packaging and shared by the license screen.
pub fn license_catalog() -> &'static Catalog {
    static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
        // build.rs validates the embedded catalog for the selected platform.
        serde_json::from_str(EMBEDDED).expect("build script validated the bundled notices")
    });
    &CATALOG
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::build_information::Report;
    use std::fs;
    #[test]
    fn bundled_notices_cover_iced_and_opus_and_preserve_export() {
        let catalog = license_catalog();
        let iced = catalog
            .packages
            .iter()
            .find(|package| package.name == "iced")
            .unwrap();
        assert!(
            iced.notices
                .iter()
                .any(|notice| catalog.text(notice).is_some())
        );
        assert!(catalog.reference("MIT").is_some());
        let opus = catalog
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
        let shortcut = catalog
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
        let root =
            crate::storage::test_fixture_root().join(format!("notices-{}", crate::random_id()));
        let settings = root.join("DataCampfire/Settings");
        let exporter = crate::reports::ReportExport::bundled(settings.clone(), "{}");
        let first = exporter.save(Report::LicenseNotices).unwrap();
        let second = exporter.save(Report::LicenseNotices).unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with(settings.join("Diagnostics")));
        assert_eq!(fs::read_to_string(first).unwrap(), EMBEDDED);
        assert_eq!(fs::read_to_string(second).unwrap(), EMBEDDED);
        fs::remove_dir_all(root).unwrap();
    }
}
