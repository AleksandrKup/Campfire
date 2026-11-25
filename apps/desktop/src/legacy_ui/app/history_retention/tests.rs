use super::*;
use crate::chat::MessageKey;
use crate::history::retention::JsonRetentionSettings;

#[test]
#[ignore = "Explicit pending retention confirmation; no approval, room or microphone"]
fn history_retention_confirmation_ui_fixture() -> anyhow::Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::initialize()?;
    let _profile_lock = paths.lock_instance()?;
    anyhow::ensure!(
        JsonRetentionSettings(paths.settings.clone())
            .load_period()
            .map_err(anyhow::Error::from_boxed)?
            == RetentionPeriod::Forever,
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
        event_loop_builder: Some(Box::new(crate::configure_test_event_loop)),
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
        JsonRetentionSettings(settings_directory)
            .load_period()
            .map_err(anyhow::Error::from_boxed)?
            == RetentionPeriod::Forever,
        "Unconfirmed choice changed policy"
    );
    anyhow::ensure!(
        std::fs::read(journal)? == before,
        "Unconfirmed choice modified history"
    );
    Ok(())
}

fn test_root() -> std::path::PathBuf {
    let root = crate::storage::test_fixture_root().join(format!(
        "retention-state-{}",
        crate::identifiers::random_id()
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
    let mut state = HistoryRetentionState::load(Box::new(JsonRetentionSettings(root.clone())));
    assert_eq!(state.period, RetentionPeriod::Forever);
    assert!(state.notice().is_some());
    assert!(state.apply(RetentionPeriod::SevenDays).is_err());
    assert_eq!(std::fs::read(&policy).unwrap(), future);
    let valid_directory = root.join("valid");
    std::fs::create_dir(&valid_directory).unwrap();
    let mut state =
        HistoryRetentionState::load(Box::new(JsonRetentionSettings(valid_directory.clone())));
    state.apply(RetentionPeriod::SevenDays).unwrap();
    let preserved = root.join("preserved");
    std::fs::rename(&valid_directory, &preserved).unwrap();
    std::fs::write(&valid_directory, b"fixture").unwrap();
    assert!(state.apply(RetentionPeriod::Forever).is_err());
    assert_eq!(state.period, RetentionPeriod::Forever);
    assert!(state.job.is_none());
    assert!(state.last_result.as_ref().unwrap().contains("не сохранена"));
    assert_eq!(
        JsonRetentionSettings(preserved).load_period().unwrap(),
        RetentionPeriod::SevenDays
    );
    assert!(root.starts_with(crate::storage::test_fixture_root()));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn live_history_cleanup_uses_receipt_times_and_discards_stale_reply_and_navigation_targets() {
    let root = test_root();
    let mut chat = super::super::chat::ChatState::new(root.join("Media"));
    let old: crate::chat::ChatMessage = serde_json::from_value(serde_json::json!({
            "id":"shared-id","author":"first-author","name":"Друг","text":"Старое","timestamp":10_000}))
    .unwrap();
    let fresh: crate::chat::ChatMessage = serde_json::from_value(serde_json::json!({
            "id":"shared-id","author":"second-author","name":"Друг","text":"Новое","timestamp":1}))
    .unwrap();
    chat.received_at.insert(MessageKey::from(&old), 10);
    chat.received_at.insert(MessageKey::from(&fresh), 100);
    chat.seen
        .extend([MessageKey::from(&old), MessageKey::from(&fresh)]);
    assert_eq!(chat.seen.len(), 2);
    assert!(!chat.seen.insert(MessageKey::from(&old)));
    chat.reply_to = Some(crate::chat::replies::ReplyReference::new(
        &old.author,
        &old.id,
    ));
    chat.message_scroll_target = Some(MessageKey::from(&old));
    chat.message_highlight = Some((MessageKey::from(&old), Instant::now()));
    chat.draft = "Черновик остаётся".into();
    chat.messages.extend([old, fresh]);
    chat.discard_old_history(50);
    assert_eq!(chat.messages.len(), 1);
    assert_eq!(chat.messages[0].author, "second-author");
    assert_eq!(chat.seen.len(), 1);
    assert_eq!(chat.received_at.len(), 1);
    assert!(chat.reply_to.is_none());
    assert!(chat.message_scroll_target.is_none());
    assert!(chat.message_highlight.is_none());
    assert_eq!(chat.draft, "Черновик остаётся");
    drop(chat);
    assert!(root.starts_with(crate::storage::test_fixture_root()));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn changing_policy_preserves_committed_prunes_even_when_the_new_policy_cannot_be_saved() {
    use crate::history::HistoryStorage;
    for fail_save in [false, true] {
        let root = test_root();
        let settings = root.join("Settings");
        let chats = root.join("Chats");
        std::fs::create_dir_all(&settings).unwrap();
        std::fs::create_dir_all(&chats).unwrap();
        let storage = HistoryStorage::new(chats.clone());
        let room_id = "b".repeat(64);
        let message: crate::chat::ChatMessage = serde_json::from_value(
            serde_json::json!({"id":"old","author":"author","name":"Друг","text":"Старое","timestamp":0}),
        ).unwrap();
        storage.append(&room_id, &message, 0).unwrap();
        let mut chat = super::super::chat::ChatState::new(root.join("Media"));
        chat.history_room = Some(room_id.clone());
        chat.seen.insert(MessageKey::from(&message));
        chat.received_at.insert(MessageKey::from(&message), 0);
        chat.message_scroll_target = Some(MessageKey::from(&message));
        chat.messages.push(message);
        chat.draft = "Сохранить черновик".into();
        let mut search = crate::ui::chat::search::all_rooms::AllRoomsSearch::default();
        search.open(Default::default());
        let mut state =
            HistoryRetentionState::load(Box::new(JsonRetentionSettings(settings.clone())));
        state.apply(RetentionPeriod::SevenDays).unwrap();
        state.job = Some(Box::new(
            crate::history::retention::CleanupJob::start(
                storage.clone(),
                RetentionPeriod::SevenDays,
                None,
            )
            .unwrap(),
        ));
        // Do not poll events: force the policy change to collect the committed
        // journal replacement that the UI has not observed yet.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !storage.load(&room_id).unwrap().is_empty() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        if fail_save {
            std::fs::rename(&settings, root.join("preserved-settings")).unwrap();
            std::fs::write(&settings, b"fixture").unwrap();
        }
        let result = state.apply(RetentionPeriod::Forever);
        assert_eq!(result.is_err(), fail_save);
        assert_eq!(state.completed_prunes.len(), 1);
        state.apply_completed_prunes(&mut chat, &mut search);
        assert!(state.completed_prunes.is_empty());
        assert!(chat.messages.is_empty());
        assert!(chat.message_scroll_target.is_none());
        assert!(chat.seen.is_empty());
        assert_eq!(chat.draft, "Сохранить черновик");
        assert!(search.is_open());
        drop((state, chat, search));
        assert!(root.starts_with(crate::storage::test_fixture_root()));
        std::fs::remove_dir_all(root).unwrap();
    }
}
