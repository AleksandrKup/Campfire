use std::{env, fmt::Write, fs, io, path::Path, path::PathBuf};

fn main() -> io::Result<()> {
    let root = Path::new("../../assets/media");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut catalog = String::from("[\n");
    for (directory, kind) in [("Emoji", "Emoji"), ("Stickers", "Sticker")] {
        for pack in sorted_entries(&root.join(directory))? {
            if !pack.file_type()?.is_dir() {
                continue;
            }
            let pack_name = pack.file_name();
            for image in sorted_entries(&pack.path())? {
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
                    "    BundledEntry {{ kind: MediaKind::{kind}, pack: {pack_name:?}, name: {name:?}, png: include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/\", {path:?})) }},",
                )
                .expect("writing to a String");
            }
        }
    }
    catalog.push_str("]\n");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo did not set OUT_DIR"));
    fs::write(output.join("bundled_media.rs"), catalog)
}

fn sorted_entries(directory: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut entries = fs::read_dir(directory)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    Ok(entries)
}
