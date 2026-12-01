use super::{Value, parse, read_vdf, tokenize};
use std::{
    collections::HashMap,
    path::{Component, Path, Prefix},
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) fn is_drive_path(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && !path.components().any(|part| part == Component::ParentDir)
}

fn object_at(path: &Path, key: &str) -> Option<HashMap<String, Value>> {
    let tokens = tokenize(&read_vdf(path)?)?;
    let Value::Object(fields) = parse(&tokens, &mut 0, 0)?.remove(key)? else {
        return None;
    };
    Some(fields)
}

fn manifest_name(library: &Path, app: &str) -> Option<String> {
    let path = library
        .join("steamapps")
        .join(format!("appmanifest_{app}.acf"));
    let fields = object_at(&path, "appstate")?;
    if !matches!(fields.get("appid"), Some(Value::Text(id)) if id == app) {
        return None;
    }
    let Value::Text(title) = fields.get("name")? else {
        return None;
    };
    let name = campfire_application::profile::status::normalize_activity(title);
    (!name.is_empty()).then_some(name)
}

pub(crate) fn game_name(root: &Path, app: u32, cancelled: &AtomicBool) -> Option<String> {
    let app = app.to_string();
    if let Some(name) = manifest_name(root, &app) {
        return Some(name);
    }
    let libraries = object_at(&root.join("steamapps/libraryfolders.vdf"), "libraryfolders")?;
    for entry in libraries.values() {
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let Value::Object(fields) = entry else {
            continue;
        };
        if !matches!(fields.get("apps"), Some(Value::Object(apps)) if apps.contains_key(&app)) {
            continue;
        }
        if let Some(Value::Text(path)) = fields.get("path")
            && is_drive_path(Path::new(path))
            && let Some(name) = manifest_name(Path::new(path), &app)
        {
            return Some(name);
        }
    }
    None
}
