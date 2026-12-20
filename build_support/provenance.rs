use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{env, fs, io, path::Path, process::Command};

fn run_git(workspace: &Path, arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        // Reading status must not refresh the watched index and make our own
        // build script dirty again immediately after it has finished.
        .arg("--no-optional-locks")
        .current_dir(workspace)
        .args(arguments)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn generate(workspace: &Path) -> Result<(), Box<dyn std::error::Error>> {
    // An exported source archive may be placed inside an unrelated repository.
    let in_repository = run_git(workspace, &["rev-parse", "--show-toplevel"])
        .and_then(|directory| fs::canonicalize(directory).ok())
        .is_some_and(|directory| directory == workspace);
    let git = |arguments: &[&str]| {
        if in_repository {
            run_git(workspace, arguments)
        } else {
            None
        }
    };
    let recursive_watch_roots = [
        "build_support",
        "apps/desktop",
        "crates",
        "assets",
        ".cargo",
    ];
    let existing_watch_roots: Vec<_> = recursive_watch_roots
        .iter()
        .map(|path| workspace.join(path))
        .filter(|path| path.is_dir())
        .collect();
    // Match the modified flag's scope without recursively watching target
    // and portable profiles inside the checkout directory. Missing paths make
    // Cargo rerun forever; an existing recursive source watch already detects
    // both deletion and restoration beneath it. Keep uncovered missing paths
    // (for example README.md) so restoring them cannot leave stale provenance.
    if let Some(paths) = git(&["ls-files", "-z"]) {
        for path in paths.split('\0').filter(|path| !path.is_empty()) {
            let path = workspace.join(path);
            if !path.exists()
                && existing_watch_roots
                    .iter()
                    .any(|root| path.starts_with(root))
            {
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    for path in ["Cargo.lock", "Cargo.toml", "LICENSE", "NOTICE"]
        .into_iter()
        .chain(recursive_watch_roots)
    {
        println!("cargo:rerun-if-changed={}", workspace.join(path).display());
    }
    // Worktrees keep HEAD and the index outside the checkout. Watch the
    // resolved paths so committing without editing a source file refreshes it.
    for name in ["HEAD", "index", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", name]).map(|path| workspace.join(path))
            && path.exists()
        {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    if let Some(reference) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) =
            git(&["rev-parse", "--git-path", &reference]).map(|path| workspace.join(path))
        && path.exists()
    {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    println!("cargo:rerun-if-env-changed=RUSTC");
    let lock = fs::read(workspace.join("Cargo.lock"))?;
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
