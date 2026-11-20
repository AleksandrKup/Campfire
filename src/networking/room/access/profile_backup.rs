use super::{AccessDecision, StoredAccess};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, path::Path};

pub(crate) fn validate_profile_access(decisions: &[AccessDecision]) -> Result<()> {
    let mut members = std::collections::BTreeSet::new();
    let mut authorities = BTreeMap::new();
    for decision in decisions {
        ensure!(
            decision.room.len() == 64
                && decision
                    .room
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "Некорректная комната в резервной копии доступа"
        );
        decision.verify(decision.authority, &decision.room)?;
        ensure!(
            members.insert((&decision.room, decision.member)),
            "Повтор решения доступа в резервной копии"
        );
        if let Some(authority) = authorities.insert(&decision.room, decision.authority) {
            ensure!(
                authority == decision.authority,
                "У комнаты указаны разные создатели"
            );
        }
    }
    Ok(())
}
fn read_access_file(path: &Path, room: &str) -> Result<Vec<AccessDecision>> {
    let stored: StoredAccess = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!(
        stored.version == 1,
        "Неподдерживаемая версия списка доступа"
    );
    validate_profile_access(&stored.decisions)?;
    ensure!(
        stored
            .decisions
            .iter()
            .all(|decision| decision.room == room),
        "Список доступа находится в файле другой комнаты"
    );
    Ok(stored.decisions)
}
pub(crate) fn export_profile_access(settings: &Path) -> Result<Vec<AccessDecision>> {
    let directory = settings.join("RoomAdmission");
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error).context("Не удалось прочитать решения доступа для резервной копии");
        }
    };
    let mut decisions = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(room) = name.strip_suffix(".access.json") else {
            continue;
        };
        ensure!(
            room.len() == 64
                && room
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "Некорректное имя файла доступа"
        );
        ensure!(
            entry.file_type()?.is_file(),
            "Решение доступа должно находиться в обычном файле"
        );
        decisions.extend(read_access_file(&entry.path(), room)?);
    }
    validate_profile_access(&decisions)?;
    Ok(decisions)
}
pub(crate) fn restore_profile_access(settings: &Path, incoming: &[AccessDecision]) -> Result<()> {
    validate_profile_access(incoming)?;
    let mut rooms: BTreeMap<&str, Vec<AccessDecision>> = BTreeMap::new();
    for decision in incoming {
        rooms
            .entry(&decision.room)
            .or_default()
            .push(decision.clone());
    }
    for (room, incoming) in rooms {
        let path = settings
            .join("RoomAdmission")
            .join(format!("{room}.access.json"));
        let current = if path.try_exists()? {
            read_access_file(&path, room)?
        } else {
            Vec::new()
        };
        let mut merged: BTreeMap<_, _> = current
            .into_iter()
            .map(|decision| (decision.member, decision))
            .collect();
        for decision in incoming {
            if let Some(current) = merged.get(&decision.member) {
                ensure!(
                    current.authority == decision.authority,
                    "Создатель комнаты в копии не совпал"
                );
                if decision.generation < current.generation {
                    continue;
                }
                if decision.generation == current.generation {
                    ensure!(
                        current == &decision,
                        "Конфликт поколений доступа при восстановлении"
                    );
                    continue;
                }
            }
            merged.insert(decision.member, decision);
        }
        let decisions: Vec<_> = merged.into_values().collect();
        validate_profile_access(&decisions)?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        crate::storage::save_json(
            &path,
            &StoredAccess {
                version: 1,
                decisions,
            },
        )?;
    }
    Ok(())
}
