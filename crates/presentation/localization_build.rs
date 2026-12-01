use serde_json::Value;
use std::{collections::BTreeMap, fmt::Write as _, fs, io, path::Path};

pub fn generate(workspace: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let directory = workspace.join("assets/locales");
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
    let (_, english) = catalogs.get("en").ok_or("Missing English catalog")?;
    for (key, default) in &russian {
        if default.trim().is_empty() {
            return Err(format!("ru: empty message {key}").into());
        }
        if english
            .get(key)
            .is_none_or(|message| message.trim().is_empty())
        {
            return Err(format!("en: missing or empty message {key}").into());
        }
    }

    let mut source = String::from("pub(crate) const LANGUAGE_CODES: &[&str] = &[\"ru\",\n");
    for (code, (_, messages)) in &catalogs {
        for key in messages.keys() {
            if !russian.contains_key(key) {
                return Err(format!("{code}: unknown message key {key}").into());
            }
        }
        writeln!(source, "{code:?},")?;
    }
    source.push_str("];\n");
    let names: Vec<_> = std::iter::once(russian_name.as_str())
        .chain(catalogs.values().map(|(name, _)| name.as_str()))
        .collect();
    writeln!(
        source,
        "pub(crate) const LANGUAGE_NAMES: &[&str] = &{names:?};"
    )?;
    source.push_str("\n#[macro_export]\nmacro_rules! tr {\n");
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
                "$crate::__render_translation!({default:?} $(, $($arguments)+)?)"
            )?;
        } else {
            source.push_str("match $crate::localization::current() {\n");
            for (index, message) in translations {
                writeln!(
                    source,
                    "{index} => $crate::__render_translation!({message:?} $(, $($arguments)+)?),"
                )?;
            }
            writeln!(
                source,
                "_ => $crate::__render_translation!({default:?} $(, $($arguments)+)?),"
            )?;
            source.push_str("}\n");
        }
        source.push_str("};\n");
    }
    source.push_str("}\n");
    fs::write(output.join("localization.rs"), source)?;
    Ok(())
}
