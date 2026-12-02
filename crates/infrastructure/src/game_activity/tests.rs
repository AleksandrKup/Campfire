use super::*;

fn selected() -> Preferences {
    Preferences {
        enabled: true,
        steam_auto: false,
        executable: Some(std::env::current_exe().unwrap()),
        name: "Synthetic game".into(),
    }
}

pub fn default_is_private_and_preferences_round_trip_without_publishing_a_path() {
    let preferences: Preferences = serde_json::from_str("{}").unwrap();
    assert!(!preferences.enabled);
    assert!(preferences.selection().unwrap().is_none());
    let enabled = selected();
    let restored: Preferences =
        serde_json::from_str(&serde_json::to_string(&enabled).unwrap()).unwrap();
    assert!(restored == enabled);
    let profile = campfire_application::profile::status::ProfilePresence {
        activity: Some("Synthetic game".into()),
        ..Default::default()
    };
    let payload = serde_json::to_string(&profile).unwrap();
    assert!(!payload.contains(&enabled.executable.unwrap().display().to_string()));
    assert!(payload.contains("Synthetic game"));
}

pub fn disabling_hiding_changing_or_stale_probe_results_cannot_publish_the_old_game() {
    let preferences = selected();
    let selection = preferences.selection().unwrap().unwrap();
    let mut activity = Activity {
        selection: Some(selection.clone()),
        detected_name: Some(preferences.name.clone()),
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
    activity.detected_name = None;
    activity.accept_result(&selection, Ok(Some(preferences.name.clone())));
    assert!(activity.public_name(&changed, true).is_none());
    let current = activity.selection.clone().unwrap();
    activity.accept_result(&current, Ok(Some(changed.name.clone())));
    assert_eq!(
        activity.public_name(&changed, true).as_deref(),
        Some("Different game")
    );
    activity.accept_result(&current, Ok(None));
    assert!(activity.public_name(&changed, true).is_none());
}

pub fn native_detection_matches_only_the_selected_image_in_the_current_session() {
    let executable = std::env::current_exe().unwrap();
    assert!(process::is_running(&executable, &AtomicBool::new(false)).unwrap());
    #[cfg(windows)]
    {
        assert!(process::is_current_session_image(
            std::process::id(),
            &executable
        ));
        assert!(!process::is_current_session_image(0, &executable));
    }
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

pub fn disabled_or_hidden_activity_does_not_start_a_process_probe() {
    let mut activity = Activity::default();
    assert!(!activity.poll(&Preferences::default(), true));
    assert!(activity.probe.is_none());
    assert!(!activity.poll(&selected(), false));
    assert!(activity.probe.is_none());
}

pub fn detection_errors_publish_once_and_clear_without_a_game_title_change() {
    let mut activity = Activity::default();
    let invalid = Preferences {
        enabled: true,
        ..Default::default()
    };
    assert!(activity.poll(&invalid, true));
    assert!(activity.error.is_some());
    assert!(activity.public_name(&invalid, true).is_none());
    assert!(!activity.poll(&invalid, true));
    assert!(activity.poll(&invalid, false));
    assert!(activity.error.is_none());
    assert!(!activity.poll(&invalid, false));

    let preferences = selected();
    let selection = preferences.selection().unwrap().unwrap();
    activity.selection = Some(selection.clone());
    activity.next_probe = Some(Instant::now() + Duration::from_secs(60));
    activity.accept_result(&selection, Err("process inspection failed".into()));
    assert!(activity.poll(&preferences, true));
    assert!(!activity.poll(&preferences, true));
    activity.accept_result(&selection, Ok(None));
    assert!(activity.poll(&preferences, true));
    assert!(activity.error.is_none());
    assert!(!activity.poll(&preferences, true));
}

#[cfg(windows)]
pub fn steam_needs_no_executable_and_never_republishes_a_cancelled_probe() {
    let manual = selected();
    let mut legacy = serde_json::to_value(&manual).unwrap();
    legacy.as_object_mut().unwrap().remove("steam_auto");
    let restored: Preferences = serde_json::from_value(legacy).unwrap();
    assert!(matches!(
        restored.selection().unwrap(),
        Some(Selection::Manual { .. })
    ));
    let steam = Preferences {
        enabled: true,
        steam_auto: true,
        ..Default::default()
    };
    let mut activity = Activity {
        selection: steam.selection().unwrap(),
        ..Default::default()
    };
    activity.accept_result(&Selection::Steam, Ok(Some("Steam game".into())));
    assert_eq!(
        activity.public_name(&steam, true).as_deref(),
        Some("Steam game")
    );
    assert!(activity.public_name(&manual, true).is_none());
    assert!(activity.public_name(&steam, false).is_none());
    let (sender, receiver) = mpsc::channel();
    activity.probe = Some(Probe {
        selection: Selection::Steam,
        cancelled: Arc::new(AtomicBool::new(false)),
        receiver,
    });
    activity.poll(&steam, false);
    activity.poll(&steam, true);
    sender.send(Ok(Some("Old session".into()))).unwrap();
    activity.poll(&steam, true);
    assert!(activity.public_name(&steam, true).is_none());
}

pub fn asynchronous_probe_publishes_and_disabling_clears_activity() {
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

pub fn closing_activity_does_not_wait_for_a_blocked_filesystem_probe() {
    let selection = selected().selection().unwrap().unwrap();
    let (entered, waiting) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (finished, completed) = mpsc::channel();
    let probe = Probe::start_with(selection, move |_selection, cancelled| {
        let _ = entered.send(());
        let _ = released.recv();
        let _ = finished.send(cancelled.load(Ordering::Relaxed));
        Ok(None)
    })
    .unwrap();
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    let activity = Activity {
        probe: Some(probe),
        ..Default::default()
    };
    let (dropped, closed) = mpsc::channel();
    let closing = std::thread::spawn(move || {
        drop(activity);
        let _ = dropped.send(());
    });
    let closed_without_waiting = closed.recv_timeout(Duration::from_secs(1)).is_ok();
    // Release even when testing the old blocking-join implementation.
    let _ = release.send(());
    let cancellation_seen = completed.recv_timeout(Duration::from_secs(2)).unwrap();
    closing.join().unwrap();
    assert!(
        closed_without_waiting,
        "Closing waited for the filesystem probe"
    );
    assert!(cancellation_seen);
}
