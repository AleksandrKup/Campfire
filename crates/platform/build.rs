use std::{env, path::Path};

fn main() {
    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc") {
        return;
    }

    // The Windows library test executable also calls the Common Controls APIs.
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build_support/windows.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
}
