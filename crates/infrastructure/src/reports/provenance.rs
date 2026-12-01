//! Decode the immutable manifest generated for the executable.

use campfire_application::build_information::{BuildInformation, BuildPackage};
use serde::Deserialize;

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

/// Read the generated build inventory bundled in the executable.
///
/// The caller supplies the manifest emitted by Campfire's build script.
pub fn build_information(manifest: &str) -> BuildInformation {
    let manifest: EmbeddedManifest = serde_json::from_str(manifest)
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
}
