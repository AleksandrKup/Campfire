use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, env, fs, io, path::Path};

pub fn validate(workspace: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let target = env::var("TARGET")?;
    let catalog_path = match target.as_str() {
        "x86_64-pc-windows-msvc" => "assets/licenses/third-party.json",
        "x86_64-unknown-linux-gnu" => "assets/licenses/third-party-linux.json",
        _ => return Err(io::Error::other(format!("No notices catalog for {target}")).into()),
    };
    let bytes = fs::read(workspace.join(catalog_path))?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(io::Error::other("Notices exceed 32 MiB").into());
    }
    let catalog: Value = serde_json::from_slice(&bytes)?;
    if catalog["schema_version"] != 1
        || catalog["target"] != target
        || catalog["cargo_lock_sha256"]
            != format!(
                "{:x}",
                Sha256::digest(fs::read(workspace.join("Cargo.lock"))?)
            )
    {
        return Err(io::Error::other(
            "Notices catalog is stale; run tools/export-third-party-notices.ps1",
        )
        .into());
    }
    let array = |field: &str| {
        catalog[field]
            .as_array()
            .ok_or_else(|| io::Error::other(format!("Missing notices {field}")))
    };
    let mut texts = HashSet::new();
    for document in array("texts")? {
        let text = document["text"]
            .as_str()
            .ok_or_else(|| io::Error::other("Notice text missing"))?;
        let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
        if document["sha256"] != digest || !texts.insert(digest) {
            return Err(io::Error::other("Notice checksum mismatch or duplicate").into());
        }
    }
    let mut references = HashSet::new();
    for document in array("reference_licenses")? {
        let text = document["text"]
            .as_str()
            .ok_or_else(|| io::Error::other("Reference text missing"))?;
        if document["sha256"] != format!("{:x}", Sha256::digest(text.as_bytes())) {
            return Err(io::Error::other("Reference checksum mismatch").into());
        }
        references.insert(
            document["identifier"]
                .as_str()
                .ok_or_else(|| io::Error::other("Reference ID missing"))?,
        );
    }
    let mut packages = HashSet::new();
    let mut application_found = false;
    for package in array("packages")? {
        let name = package["name"]
            .as_str()
            .ok_or_else(|| io::Error::other("Notice package name missing"))?;
        let version = package["version"]
            .as_str()
            .ok_or_else(|| io::Error::other("Notice package version missing"))?;
        if !packages.insert((name, version)) {
            return Err(io::Error::other("Duplicate notice package").into());
        }
        let notices = package["notices"]
            .as_array()
            .ok_or_else(|| io::Error::other("Notices missing"))?;
        let declared_references = package["reference_license_ids"]
            .as_array()
            .ok_or_else(|| io::Error::other("Reference IDs missing"))?;
        if notices.is_empty() && declared_references.is_empty() {
            return Err(io::Error::other("Package has no license text").into());
        }
        if name == "campfire" {
            if application_found
                || version != env!("CARGO_PKG_VERSION")
                || package["license_expression"] != "Apache-2.0"
            {
                return Err(io::Error::other("Campfire license metadata is stale").into());
            }
            for path in ["LICENSE", "NOTICE"] {
                let contents = fs::read_to_string(workspace.join(path))?.replace("\r\n", "\n");
                let digest = format!("{:x}", Sha256::digest(contents.as_bytes()));
                if !notices
                    .iter()
                    .any(|entry| entry["path"] == path && entry["sha256"] == digest)
                {
                    return Err(io::Error::other(format!("Regenerate notices for {path}")).into());
                }
            }
            application_found = true;
        }
        if notices.is_empty()
            || package["license_expression"] == "MPL-2.0"
            || package.get("source_url").is_some()
        {
            let archive = format!("https://static.crates.io/crates/{name}/{name}-{version}.crate");
            if package["source_url"] != archive {
                return Err(
                    io::Error::other(format!("Missing or stale source link for {name}")).into(),
                );
            }
        }
        for notice in notices {
            if !notice["sha256"]
                .as_str()
                .is_some_and(|digest| texts.contains(digest))
            {
                return Err(io::Error::other("Notice document absent").into());
            }
        }
        for reference in declared_references {
            if !reference.as_str().is_some_and(|id| references.contains(id)) {
                return Err(io::Error::other("Reference document absent").into());
            }
        }
    }
    if !application_found {
        return Err(io::Error::other("Campfire notices missing").into());
    }
    Ok(())
}
