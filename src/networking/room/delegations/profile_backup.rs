use super::{AdmissionDelegation, StoredDelegations};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(crate) fn validate_profile_delegations(decisions: &[AdmissionDelegation]) -> Result<()> {
    let mut members = BTreeSet::new();
    let mut authorities = BTreeMap::new();
    for decision in decisions {
        ensure!(
            decision.room.len() == 64
                && decision
                    .room
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "Некорректная комната в копии полномочий"
        );
        decision.verify(decision.authority, &decision.room)?;
        ensure!(
            members.insert((&decision.room, decision.member)),
            "Повтор полномочий участника в копии"
        );
        if let Some(authority) = authorities.insert(&decision.room, decision.authority) {
            ensure!(
                authority == decision.authority,
                "У комнаты указаны разные создатели полномочий"
            );
        }
    }
    Ok(())
}
fn read_file(path: &Path, room: &str) -> Result<Vec<AdmissionDelegation>> {
    let stored: StoredDelegations = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!(
        stored.version == 1,
        "Неподдерживаемая версия полномочий допуска"
    );
    validate_profile_delegations(&stored.decisions)?;
    ensure!(
        stored
            .decisions
            .iter()
            .all(|decision| decision.room == room),
        "Файл полномочий относится к другой комнате"
    );
    Ok(stored.decisions)
}
pub(crate) fn export_profile_delegations(settings: &Path) -> Result<Vec<AdmissionDelegation>> {
    let directory = settings.join("RoomAdmission");
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("Не удалось прочитать полномочия для копии"),
    };
    let mut decisions = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(room) = name.strip_suffix(".delegates.json") else {
            continue;
        };
        ensure!(
            room.len() == 64
                && room
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "Некорректное имя файла полномочий"
        );
        ensure!(
            entry.file_type()?.is_file(),
            "Полномочия должны находиться в обычном файле"
        );
        decisions.extend(read_file(&entry.path(), room)?);
    }
    validate_profile_delegations(&decisions)?;
    Ok(decisions)
}
pub(crate) fn restore_profile_delegations(
    settings: &Path,
    incoming: &[AdmissionDelegation],
) -> Result<()> {
    validate_profile_delegations(incoming)?;
    let mut rooms: BTreeMap<&str, Vec<AdmissionDelegation>> = BTreeMap::new();
    for decision in incoming {
        rooms
            .entry(&decision.room)
            .or_default()
            .push(decision.clone());
    }
    for (room, incoming) in rooms {
        let path = settings
            .join("RoomAdmission")
            .join(format!("{room}.delegates.json"));
        let current = if path.try_exists()? {
            read_file(&path, room)?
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
                    "Создатель полномочий в копии не совпал"
                );
                if decision.generation < current.generation {
                    continue;
                }
                if decision.generation == current.generation {
                    ensure!(
                        *current == decision,
                        "Конфликт поколений полномочий при восстановлении"
                    );
                    continue;
                }
                ensure!(
                    decision.permission_epoch >= current.permission_epoch
                        && (decision.may_admit == current.may_admit
                            || decision.permission_epoch > current.permission_epoch),
                    "Копия нарушает последовательность отзыва полномочий"
                );
            }
            merged.insert(decision.member, decision);
        }
        let decisions: Vec<_> = merged.into_values().collect();
        validate_profile_delegations(&decisions)?;
        let bytes = serde_json::to_vec_pretty(&StoredDelegations {
            version: 1,
            decisions,
        })?;
        std::fs::create_dir_all(path.parent().context("Не найдена папка полномочий")?)?;
        crate::storage::write_atomically(&path, &bytes)?;
    }
    Ok(())
}
