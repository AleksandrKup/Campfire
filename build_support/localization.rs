use serde_json::Value;
use std::{collections::BTreeMap, fmt::Write as _, fs, io, path::Path};

pub fn generate(output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let directory = "assets/locales";
    println!("cargo:rerun-if-changed={directory}");
    let mut catalogs = BTreeMap::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let code = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| {
                io::Error::other(format!("Invalid language filename: {}", path.display()))
            })?;
        let mut catalog: Value = serde_json::from_str(&fs::read_to_string(&path)?)
            .map_err(|error| io::Error::other(format!("{}: {error}", path.display())))?;
        let name = catalog["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| io::Error::other(format!("{code}: missing language name")))?
            .to_owned();
        let messages: BTreeMap<String, String> = serde_json::from_value(catalog["messages"].take())
            .map_err(|error| io::Error::other(format!("{code}: {error}")))?;
        catalogs.insert(code.to_owned(), (name, messages));
    }
    let (russian_name, russian) = catalogs.remove("ru").ok_or("Missing Russian catalog")?;
    let mut source = format!(
        "pub(crate) const LANGUAGES: &[Language] = &[Language {{ code: \"ru\", name: {russian_name:?} }},\n"
    );
    for (code, (name, messages)) in &catalogs {
        for key in messages.keys() {
            if !russian.contains_key(key) {
                return Err(format!("{code}: unknown message key {key}").into());
            }
        }
        writeln!(source, "Language {{ code: {code:?}, name: {name:?} }},")?;
    }
    source.push_str("];\n\nmacro_rules! tr {\n");
    // Keep each translation a Rust literal so Rust can validate format strings
    // and their arguments at the call site.
    for (key, default) in &russian {
        if !key.starts_with(|character: char| character.is_ascii_lowercase())
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        {
            return Err(format!("ru: invalid message key {key}").into());
        }
        let translations = catalogs
            .values()
            .enumerate()
            .filter_map(|(index, (_, messages))| Some((index + 1, messages.get(key)?)))
            .filter(|(_, message)| *message != default)
            .collect::<Vec<_>>();
        writeln!(source, "({key} $(, $($arguments:tt)+)?) => {{")?;
        if translations.is_empty() {
            writeln!(
                source,
                "$crate::localization::render!({default:?} $(, $($arguments)+)?)"
            )?;
        } else {
            source.push_str("match $crate::localization::current() {\n");
            for (index, message) in translations {
                writeln!(
                    source,
                    "{index} => $crate::localization::render!({message:?} $(, $($arguments)+)?),"
                )?;
            }
            writeln!(
                source,
                "_ => $crate::localization::render!({default:?} $(, $($arguments)+)?),"
            )?;
            source.push_str("}\n");
        }
        source.push_str("};\n");
    }
    source.push_str("}\n");
    fs::write(output.join("localization.rs"), source)?;
    Ok(())
}
