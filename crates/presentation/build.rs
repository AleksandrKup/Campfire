use std::{env, path::Path};

mod localization_build;

fn main() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = env::var_os("OUT_DIR").expect("Cargo did not set OUT_DIR");
    println!("cargo:rerun-if-changed=../../assets/locales");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=localization_build.rs");
    localization_build::generate(&workspace, Path::new(&output))
        .expect("Invalid localization catalogs");
}
