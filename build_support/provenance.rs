use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{env, fs, io, path::Path, process::Command};

fn git(arguments: &[&str]) -> Option<String> {
    // An exported source archive may be placed inside an unrelated repository.
    let root = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !root.status.success()
        || fs::canonicalize(String::from_utf8_lossy(&root.stdout).trim()).ok()?
            != fs::canonicalize(env::var_os("CARGO_MANIFEST_DIR")?).ok()?
    {
        return None;
    }
    let output = Command::new("git").args(arguments).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn generate() -> Result<(), Box<dyn std::error::Error>> {
    // Match the modified flag's scope without recursively watching target
    // and portable profiles inside the checkout directory.
    if let Some(paths) = git(&["ls-files", "-z"]) {
        for path in paths.split('\0').filter(|path| !path.is_empty()) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    for path in [
        "Cargo.lock",
        "Cargo.toml",
        "build.rs",
        "build_support",
        "src",
        "assets",
        ".cargo",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    // Worktrees keep HEAD and the index outside the checkout. Watch the
    // resolved paths so committing without editing a source file refreshes it.
    for name in ["HEAD", "index", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", name])
            && Path::new(&path).exists()
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    if let Some(reference) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) = git(&["rev-parse", "--git-path", &reference])
        && Path::new(&path).exists()
    {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=RUSTC");
    let lock = fs::read("Cargo.lock")?;
    let parsed: toml::Value = toml::from_str(std::str::from_utf8(&lock)?)?;
    let mut packages: Vec<Value> = parsed
        .get("package")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| io::Error::other("Cargo.lock has no packages"))?
        .iter()
        .map(|package| {
            let text = |field| package.get(field).and_then(toml::Value::as_str);
            // Do not export registry/git URLs: these may contain credentials,
            // private hostnames or checkout locations in a future dependency.
            json!({
                "name": text("name"), "version": text("version"),
                "source_kind": match text("source") {
                    Some(source) if source.starts_with("registry+") => "registry",
                    Some(source) if source.starts_with("git+") => "git",
                    Some(_) => "other", None => "workspace",
                },
                "registry_checksum_sha256": text("checksum"),
            })
        })
        .collect();
    packages.sort_by(|first, second| {
        (first["name"].as_str(), first["version"].as_str())
            .cmp(&(second["name"].as_str(), second["version"].as_str()))
    });
    let revision = git(&["rev-parse", "HEAD"])
        .filter(|value| value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let dirty = revision
        .as_ref()
        .and_then(|_| git(&["status", "--porcelain", "--untracked-files=no"]))
        .map(|status| !status.is_empty());
    let compiler = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg("--version")
        .output()?;
    if !compiler.status.success() {
        return Err(io::Error::other("rustc --version failed").into());
    }
    let manifest = json!({
        "schema_version": 1,
        "application": "Campfire", "version": env::var("CARGO_PKG_VERSION")?,
        "git_revision": revision, "modified_checkout": dirty,
        "modification_scope": "Git-tracked files only; untracked and ignored files are excluded",
        "rustc": String::from_utf8(compiler.stdout)?.trim(),
        "target": env::var("TARGET")?, "profile": env::var("PROFILE")?,
        "cargo_lock_sha256": format!("{:x}", Sha256::digest(&lock)),
        "inventory_scope": "all Cargo.lock packages, including build, dev and other target dependencies; not an installed runtime inventory",
        "packages": packages,
    });
    fs::write(
        Path::new(&env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR missing"))?)
            .join("build-manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    Ok(())
}
