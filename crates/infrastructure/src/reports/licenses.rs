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
        let check_notices = |name: &str, paths: &[&str]| {
            let package = catalog
                .packages
                .iter()
                .find(|entry| entry.name == name)
                .unwrap_or_else(|| panic!("Missing package {name}"));
            for path in paths {
                assert!(
                    package.notices.iter().any(|notice| notice.path == *path
                        && catalog
                            .text(notice)
                            .is_some_and(|text| !text.trim().is_empty())),
                    "Missing {path} for {name}"
                );
            }
        };
        check_notices("campfire", &["LICENSE", "NOTICE"]);
        for name in [
            "gpu-alloc",
            "gpu-alloc-types",
            "gpu-descriptor",
            "gpu-descriptor-types",
        ] {
            check_notices(name, &["COPYING", "license/APACHE", "license/MIT"]);
        }
        for name in [
            "lyon",
            "lyon_algorithms",
            "lyon_geom",
            "lyon_path",
            "lyon_tessellation",
        ] {
            check_notices(name, &["LICENSE-APACHE", "LICENSE-MIT"]);
        }
        for name in [
            "ebml-iterable-specification",
            "ebml-iterable-specification-derive",
            "iced_tiny_skia",
        ] {
            check_notices(name, &["LICENSE"]);
        }
        if cfg!(windows) {
            for name in ["webview2-com", "webview2-com-macros", "webview2-com-sys"] {
                check_notices(name, &["LICENSE"]);
            }
        }
        check_notices(
            "campfire-rnnoise",
            &["LICENSE", "MODEL-LICENSE-STATUS.txt", "NOTICE"],
        );
        for package in &catalog.packages {
            if package.notices.is_empty() || package.name == "option-ext" {
                let expected = format!(
                    "https://static.crates.io/crates/{0}/{0}-{1}.crate",
                    package.name, package.version
                );
                assert_eq!(package.source_url.as_deref(), Some(expected.as_str()));
            }
        }
        if cfg!(target_os = "linux") {
            check_notices("option-ext", &["LICENSE.txt"]);
            let video = catalog
                .packages
                .iter()
                .find(|package| package.name == "moq-vaapi")
                .unwrap();
            let authors = format!(
                "https://docs.rs/crate/moq-vaapi/{}/source/Cargo.toml.orig",
                video.version
            );
            assert_eq!(video.authors_url.as_deref(), Some(authors.as_str()));
            check_notices(
                "moq-vaapi",
                &["LICENSE", "LICENSE.cros-codecs", "LICENSE.libva"],
            );
        }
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
        let reference_package = if cfg!(windows) { "mslnk" } else { "enum-assoc" };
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
