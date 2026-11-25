use std::{env, fs, io, path::Path};
#[path = "build_support/licenses.rs"]
mod licenses;
#[path = "build_support/localization.rs"]
mod localization;
#[path = "build_support/provenance.rs"]
mod provenance;

fn main() {
    provenance::generate().expect("Could not record build provenance");
    licenses::validate().expect("Invalid third-party notices catalog");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // Replace wall-clock PE timestamps with the linker's content hash.
        println!("cargo:rustc-link-arg-bin=campfire=/Brepro");
    }
    println!("cargo:rerun-if-changed=assets/Campfire.ico");
    println!("cargo:rerun-if-changed=assets/media");
    let output = env::var_os("OUT_DIR").expect("Cargo did not set OUT_DIR");
    localization::generate(Path::new(&output)).expect("Invalid localization catalogs");
    fs::write(
        Path::new(&output).join("bundled_media.rs"),
        bundled_media_catalog().expect("Could not read the bundled media packs"),
    )
    .expect("Could not write the bundled media catalog");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/Campfire.ico")
            .set("ProductName", "Campfire")
            .set("FileDescription", "Campfire — общение с друзьями")
            .compile()
            .expect("Could not embed Campfire icon");
    }
}

fn bundled_media_catalog() -> io::Result<String> {
    use std::fmt::Write as _;

    let mut catalog = String::from("&[\n");
    for (directory, kind) in [("Emoji", "Emoji"), ("Stickers", "Sticker")] {
        let root = Path::new("assets/media").join(directory);
        let mut packs = fs::read_dir(root)?.collect::<io::Result<Vec<_>>>()?;
        packs.sort_by_key(fs::DirEntry::file_name);
        for pack in packs {
            if !pack.file_type()?.is_dir() {
                continue;
            }
            let pack_name = pack.file_name();
            let mut images = fs::read_dir(pack.path())?.collect::<io::Result<Vec<_>>>()?;
            images.sort_by_key(fs::DirEntry::file_name);
            for image in images {
                let path = image.path();
                if !image.file_type()?.is_file()
                    || !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                {
                    continue;
                }
                let name = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Bundled PNG name must be Unicode",
                        )
                    })?;
                writeln!(
                    catalog,
                    "    BundledMedia {{ kind: MediaKind::{kind}, pack: {pack_name:?}, name: {name:?}, png: include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/\", {path:?})) }},"
                )
                .expect("Writing to a String cannot fail");
            }
        }
    }
    catalog.push_str("]\n");
    Ok(catalog)
}
