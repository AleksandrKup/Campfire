use super::*;
use crate::history::MessageKey;

#[test]
#[ignore = "Explicit pending retention confirmation; no approval, room or microphone"]
fn history_retention_confirmation_ui_fixture() -> anyhow::Result<()> {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::DataPaths::initialize()?;
    let _profile_lock = paths.lock_instance()?;
    anyhow::ensure!(
        RetentionPolicy::load(&paths.settings)?.period == RetentionPeriod::Forever,
        "Fixture requires disabled retention"
    );
    let journal = paths.chats.join(format!("{}.jsonl", "c".repeat(64)));
    if !journal.exists() {
        let bytes = serde_json::to_vec(
            &serde_json::json!({"id":"keep-until-confirmed","author":"synthetic-author","name":"Друг","text":"Не удалять без подтверждения","timestamp":0}),
        )?;
        std::fs::write(&journal, bytes)?;
    }
    let before = std::fs::read(&journal)?;
    let settings_directory = paths.settings.clone();
    let loaded = crate::app::load_settings(&paths.settings)?;
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_title("Проверка срока истории")
            .with_inner_size([1100.0, 820.0]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation_context| {
            let mut app = crate::app::Campfire::new(creation_context, paths, loaded, preferences);
            app.settings_dialog = true;
            app.settings_page = crate::ui::settings::SettingsPage::Application;
            app.history_retention.candidate = Some(RetentionPeriod::SevenDays);
            Ok(Box::new(app))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Retention fixture: {error}"))?;
    anyhow::ensure!(
        RetentionPolicy::load(&settings_directory)?.period == RetentionPeriod::Forever,
        "Unconfirmed choice changed policy"
    );
    anyhow::ensure!(
        std::fs::read(journal)? == before,
        "Unconfirmed choice modified history"
    );
    Ok(())
}

fn test_root() -> std::path::PathBuf {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!(
            "retention-state-{}",
            crate::networking::room::random_id()
        ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn unreadable_policy_and_failed_save_never_enable_session_cleanup() {
    let root = test_root();
    let policy = root.join("history-retention.json");
    let future = br#"{"schema_version":2,"period":"seven_days"}"#;
    std::fs::write(&policy, future).unwrap();
    let mut state = HistoryRetentionState::load(&root);
    assert_eq!(state.policy.period, RetentionPeriod::Forever);
    assert!(state.notice().is_some());
    assert!(state.apply(&root, RetentionPeriod::SevenDays).is_err());
    assert_eq!(std::fs::read(&policy).unwrap(), future);
    let valid_directory = root.join("valid");
    std::fs::create_dir(&valid_directory).unwrap();
    let mut state = HistoryRetentionState::load(&valid_directory);
    state
        .apply(&valid_directory, RetentionPeriod::SevenDays)
        .unwrap();
    let inaccessible_directory = root.join("not-a-directory");
    std::fs::write(&inaccessible_directory, b"fixture").unwrap();
    assert!(
        state
            .apply(&inaccessible_directory, RetentionPeriod::Forever)
            .is_err()
    );
    assert_eq!(state.policy.period, RetentionPeriod::Forever);
    assert!(state.job.is_none());
    assert!(state.last_result.as_ref().unwrap().contains("не сохранена"));
    assert_eq!(
        RetentionPolicy::load(&valid_directory).unwrap().period,
        RetentionPeriod::SevenDays
    );
    assert!(root.starts_with(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn live_history_cleanup_uses_receipt_times_and_discards_stale_reply_and_navigation_targets() {
    let root = test_root();
    let mut chat = super::super::chat::ChatState::new(root.join("Media"));
    let old: crate::networking::room::ChatMessage = serde_json::from_value(serde_json::json!({
            "id":"old","author":"author","name":"Друг","text":"Старое","timestamp":10_000}))
    .unwrap();
    let fresh: crate::networking::room::ChatMessage = serde_json::from_value(serde_json::json!({
            "id":"fresh","author":"author","name":"Друг","text":"Новое","timestamp":1}))
    .unwrap();
    chat.received_at.insert(MessageKey::from(&old), 10);
    chat.received_at.insert(MessageKey::from(&fresh), 100);
    chat.seen.extend([old.id.clone(), fresh.id.clone()]);
    chat.reply_to = Some(crate::chat::replies::ReplyReference::new(
        &old.author,
        &old.id,
    ));
    chat.message_scroll_target = Some(old.id.clone());
    chat.message_highlight = Some((old.id.clone(), Instant::now()));
    chat.draft = "Черновик остаётся".into();
    chat.messages.extend([old, fresh]);
    chat.discard_old_history(50);
    assert_eq!(chat.messages.len(), 1);
    assert_eq!(chat.messages[0].id, "fresh");
    assert_eq!(chat.seen.len(), 1);
    assert_eq!(chat.received_at.len(), 1);
    assert!(chat.reply_to.is_none());
    assert!(chat.message_scroll_target.is_none());
    assert!(chat.message_highlight.is_none());
    assert_eq!(chat.draft, "Черновик остаётся");
    drop(chat);
    assert!(root.starts_with(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")));
    std::fs::remove_dir_all(root).unwrap();
}
