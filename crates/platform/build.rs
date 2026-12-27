use std::{env, path::Path};

fn main() {
    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc") {
        return;
    }

    // The Windows library test executable also calls the Common Controls APIs.
    let relative = Path::new("../../build_support/windows.manifest");
    let manifest = env::current_dir()
        .expect("Missing Cargo package directory")
        .join(relative);
    println!("cargo:rerun-if-changed={}", relative.display());
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
}
