use crate::steam::library;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_registry::Key;

fn running_session(steam: &Key) -> Option<(u32, u32)> {
    let app = steam.get_u32("RunningAppID").ok()?;
    if app == 0 {
        return None;
    }
    let client = steam.open("ActiveProcess").ok()?.get_u32("pid").ok()?;
    (client != 0).then_some((client, app))
}

pub(super) fn current_game(cancelled: &AtomicBool) -> Option<String> {
    // The fixed test-slot EXEs never read the operator's Steam activity.
    if cfg!(test) || cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let steam = windows_registry::CURRENT_USER
        .open(r"Software\Valve\Steam")
        .ok()?;
    let root = PathBuf::from(steam.get_string("SteamPath").ok()?);
    detect(
        &root,
        cancelled,
        || running_session(&steam),
        |client| super::process::is_current_session_image(client, &root.join("steam.exe")),
    )
}

fn detect(
    root: &Path,
    cancelled: &AtomicBool,
    mut session: impl FnMut() -> Option<(u32, u32)>,
    is_client: impl FnOnce(u32) -> bool,
) -> Option<String> {
    let (client, app) = session()?;
    if app == 0
        || !library::is_drive_path(root)
        || cancelled.load(Ordering::Relaxed)
        || !is_client(client)
    {
        return None;
    }
    let name = library::game_name(root, app, cancelled)?;
    // A slow library read may outlive a game switch or a Steam restart.
    (session() == Some((client, app)) && !cancelled.load(Ordering::Relaxed)).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reports_only_a_confirmed_game_from_the_same_live_steam_session() -> anyhow::Result<()> {
        let fixture = crate::storage::test_fixture_root().join(format!(
            "steam-games-{}",
            crate::networking::room::random_id()
        ));
        let other = fixture.join("Other Library");
        fs::create_dir_all(fixture.join("steamapps"))?;
        fs::create_dir_all(other.join("steamapps"))?;
        let manifest = |id, name| format!(r#""AppState" {{ "appid" "{id}" "name" "{name}" }}"#);
        fs::write(
            fixture.join("steamapps/appmanifest_12.acf"),
            manifest(12, "First Game"),
        )?;
        fs::write(
            other.join("steamapps/appmanifest_300.acf"),
            manifest(300, "Другая игра"),
        )?;
        let library_path = other.display().to_string().replace('\\', "\\\\");
        fs::write(
            fixture.join("steamapps/libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "1" {{ "path" "{library_path}" "apps" {{ "300" "42" }} }} }}"#
            ),
        )?;
        let cancelled = AtomicBool::new(false);
        let check = |before, after, live| {
            let mut samples = [before, after].into_iter();
            detect(
                &fixture,
                &cancelled,
                || samples.next().flatten(),
                |pid| live && pid == 7,
            )
        };
        let first = Some((7, 12));
        let second = Some((7, 300));
        assert_eq!(check(first, first, true).as_deref(), Some("First Game"));
        assert_eq!(check(second, second, true).as_deref(), Some("Другая игра"));
        assert!(check(None, None, true).is_none());
        assert!(check(first, None, true).is_none());
        assert!(check(first, second, true).is_none());
        assert!(check(first, Some((8, 12)), true).is_none());
        assert!(check(first, first, false).is_none());
        assert!(check(Some((7, 0)), Some((7, 0)), true).is_none());
        fs::write(
            other.join("steamapps/appmanifest_300.acf"),
            manifest(999, "Wrong title"),
        )?;
        assert!(check(second, second, true).is_none());
        cancelled.store(true, Ordering::Relaxed);
        assert!(check(first, first, true).is_none());
        fs::remove_dir_all(fixture)?;
        Ok(())
    }
}
