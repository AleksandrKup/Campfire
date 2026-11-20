use super::*;

fn selected() -> Preferences {
    Preferences {
        enabled: true,
        executable: Some(std::env::current_exe().unwrap()),
        name: "Synthetic game".into(),
    }
}

#[test]
fn default_is_private_and_preferences_round_trip_without_publishing_a_path() {
    let preferences: Preferences = serde_json::from_str("{}").unwrap();
    assert!(!preferences.enabled);
    assert!(preferences.selection().unwrap().is_none());
    let enabled = selected();
    let restored: Preferences =
        serde_json::from_str(&serde_json::to_string(&enabled).unwrap()).unwrap();
    assert!(restored == enabled);
    let profile = crate::profile_presence::ProfilePresence {
        activity: Some("Synthetic game".into()),
        ..Default::default()
    };
    let payload = serde_json::to_string(&profile).unwrap();
    assert!(!payload.contains(&enabled.executable.unwrap().display().to_string()));
    assert!(payload.contains("Synthetic game"));
}

#[test]
fn disabling_hiding_changing_or_stale_probe_results_cannot_publish_the_old_game() {
    let preferences = selected();
    let selection = preferences.selection().unwrap().unwrap();
    let mut activity = Activity {
        selection: Some(selection.clone()),
        running: true,
        ..Default::default()
    };
    assert_eq!(
        activity.public_name(&preferences, true).as_deref(),
        Some("Synthetic game")
    );
    assert!(activity.public_name(&preferences, false).is_none());
    let mut disabled = preferences.clone();
    disabled.enabled = false;
    assert!(activity.public_name(&disabled, true).is_none());
    let mut changed = preferences.clone();
    changed.name = "Different game".into();
    assert!(activity.public_name(&changed, true).is_none());
    activity.selection = changed.selection().unwrap();
    activity.running = false;
    activity.accept_result(&selection, Ok(true));
    assert!(activity.public_name(&changed, true).is_none());
    let current = activity.selection.clone().unwrap();
    activity.accept_result(&current, Ok(true));
    assert_eq!(
        activity.public_name(&changed, true).as_deref(),
        Some("Different game")
    );
    activity.accept_result(&current, Ok(false));
    assert!(activity.public_name(&changed, true).is_none());
}

#[test]
fn native_detection_matches_only_the_selected_image_in_the_current_session() {
    let executable = std::env::current_exe().unwrap();
    assert!(process::is_running(&executable, &AtomicBool::new(false)).unwrap());
    assert!(process::is_running(&executable, &AtomicBool::new(true)).is_err());
    assert!(
        process::is_running(
            &executable.with_extension("not-a-running-exe"),
            &AtomicBool::new(false)
        )
        .is_err()
    );
    let mut preferences = selected();
    preferences.executable = Some(PathBuf::from("relative.exe"));
    assert!(preferences.selection().is_err());
    preferences = selected();
    preferences.name = "\n\0".into();
    assert!(preferences.selection().is_err());
    assert_eq!(
        normalize_name(&format!("\n{}", "🔥".repeat(100)))
            .chars()
            .count(),
        64
    );
}

#[test]
fn disabled_or_hidden_activity_does_not_start_a_process_probe() {
    let mut activity = Activity::default();
    assert!(!activity.poll(&Preferences::default(), true));
    assert!(activity.probe.is_none());
    assert!(!activity.poll(&selected(), false));
    assert!(activity.probe.is_none());
}

#[test]
fn asynchronous_probe_publishes_and_disabling_clears_activity() {
    let mut preferences = selected();
    let mut activity = Activity::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if activity.poll(&preferences, true) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Probe did not publish: {:?}",
            activity.error
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        activity.public_name(&preferences, true).as_deref(),
        Some("Synthetic game")
    );
    preferences.enabled = false;
    assert!(activity.poll(&preferences, true));
    assert!(activity.public_name(&preferences, true).is_none());
    assert!(activity.probe.is_none());
}
