use super::{Settings, load_settings};

#[test]
fn interface_language_defaults_to_russian_and_survives_profile_reload() {
    use crate::localization::{select, selected_language, tr};

    let mut settings: Settings = serde_json::from_str(r#"{"name":"Campfire"}"#).unwrap();
    assert_eq!(settings.interface_language, "ru");
    select(&settings.interface_language);
    assert_eq!(tr!(settings), "Настройки");

    settings.interface_language = "en".into();
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(restored.interface_language, "en");
    select(&restored.interface_language);
    assert_eq!(selected_language().name, "English");
    assert_eq!(tr!(settings), "Settings");
    assert_eq!(tr!(welcome_to, "General"), "Welcome to #General");
    assert_eq!(tr!(unread, "Campfire", unread = 4), "Campfire · unread: 4");

    select("unknown-language");
    assert_eq!(selected_language().code, "ru");
    assert_eq!(tr!(settings), "Настройки");
}

#[test]
fn steam_startup_fills_missing_fields_and_respects_an_explicit_avatar_removal() {
    let avatar = crate::profile_avatar::ProfileAvatar::solid_for_test([7, 11, 13, 255]);
    let lookup = |include_avatar: bool| {
        Some(crate::steam::SteamProfile {
            nickname: "Steam".into(),
            avatar: include_avatar.then(|| avatar.clone()),
        })
    };
    let mut named: Settings = serde_json::from_str(r#"{"name":"Campfire"}"#).unwrap();
    assert!(named.fill_missing_steam_profile(lookup));
    assert_eq!(named.name, "Campfire");
    let mut restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&named).unwrap()).unwrap();
    assert_eq!(restored.avatar.as_ref(), Some(&avatar));
    assert!(!restored.fill_missing_steam_profile(|_| panic!("profile is complete")));

    restored.name.clear();
    assert!(restored.fill_missing_steam_profile(|include_avatar| {
        assert!(!include_avatar);
        lookup(false)
    }));
    assert_eq!(restored.name, "Steam");
    assert_eq!(restored.avatar.as_ref(), Some(&avatar));

    let mut removed: Settings =
        serde_json::from_str(r#"{"name":"Campfire","steam_avatar_dismissed":true}"#).unwrap();
    assert!(!removed.fill_missing_steam_profile(|_| panic!("avatar was explicitly removed")));
    assert!(removed.avatar.is_none());
}

#[test]
fn channel_selection_and_drafts_survive_settings_reload_without_mixing_rooms() {
    use crate::chat::channels::TextChannel;
    let mut settings = Settings::default();
    settings.drafts.remember("room", "General draft");
    settings
        .drafts
        .remember(&TextChannel::Games.scope("room"), "Game draft");
    settings
        .selected_text_channels
        .insert("room".into(), TextChannel::Games);
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(
        restored.selected_text_channels.get("room"),
        Some(&TextChannel::Games)
    );
    assert!(!restored.selected_text_channels.contains_key("other-room"));
    assert_eq!(restored.drafts.text("room"), "General draft");
    assert_eq!(
        restored.drafts.text(&TextChannel::Games.scope("room")),
        "Game draft"
    );
    assert_eq!(restored.schema_version, super::SETTINGS_SCHEMA_VERSION);
}

#[test]
fn local_pins_survive_settings_reload_without_modifying_other_preferences() {
    let mut settings: Settings =
        serde_json::from_str(r#"{"name":"Synthetic","screen_fps":30}"#).unwrap();
    assert_eq!(
        settings.pinned_messages.in_room("synthetic-room").count(),
        0
    );
    let key = serde_json::from_value(serde_json::json!({"author":"peer", "id":"message"})).unwrap();
    settings
        .pinned_messages
        .set("synthetic-room", key, true)
        .unwrap();
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(
        restored.pinned_messages.in_room("synthetic-room").count(),
        1
    );
    assert_eq!(restored.name, "Synthetic");
    assert_eq!(restored.screen_frames_per_second, 30);
}

#[test]
fn appearance_is_saved_with_existing_settings_and_does_not_change_unrelated_choices() {
    let mut settings: Settings =
        serde_json::from_str(r#"{"name":"Synthetic profile","screen_fps":30}"#).unwrap();
    assert_eq!(
        settings.appearance,
        crate::ui::theme::Preferences::default()
    );
    settings.appearance = serde_json::from_str(r#"{"theme":"slate","accent":"blue"}"#).unwrap();
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(restored.appearance, settings.appearance);
    assert_eq!(restored.name, "Synthetic profile");
    assert_eq!(restored.screen_frames_per_second, 30);
}

#[test]
fn global_bindings_and_hidden_call_chat_survive_a_portable_profile_reload() {
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert!(settings.show_call_chat);
    assert!(
        settings
            .global_shortcuts
            .entries
            .iter()
            .all(|entry| !entry.enabled)
    );
    settings.show_call_chat = false;
    settings.global_shortcuts.entries[0].enabled = true;
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert!(!restored.show_call_chat);
    assert_eq!(settings.global_shortcuts, restored.global_shortcuts);
}

#[test]
fn screen_encoder_choice_is_portable_and_old_profiles_keep_hardware() {
    use crate::media::video::encoder_options::EncoderMode;
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(settings.screen_encoder, EncoderMode::Hardware);
    settings.screen_encoder = EncoderMode::Software;
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(restored.screen_encoder, EncoderMode::Software);
    assert_eq!(restored.screen_resolution, super::ShareResolution::Original);
    assert_eq!(restored.screen_frames_per_second, 60);
}

#[test]
fn audio_source_defaults_preserve_legacy_profiles_and_saved_choices() {
    use crate::media::desktop_audio::SourceSelection;
    let mut settings: Settings = serde_json::from_str(r#"{"share_audio":false}"#).unwrap();
    assert!(!settings.share_audio);
    assert!(settings.share_audio_source == SourceSelection::FollowVideo);
    settings.share_audio_source = SourceSelection::OtherWindow;
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert!(!restored.share_audio);
    assert!(restored.share_audio_source == SourceSelection::OtherWindow);
    assert!(
        !serde_json::to_value(&restored)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("selected_audio_window")
    );
}

#[test]
fn profile_presence_defaults_and_custom_status_survive_profile_serialization() {
    let mut settings: Settings = serde_json::from_str(r#"{"name":"Друг"}"#).unwrap();
    assert_eq!(
        settings.profile_presence,
        crate::profile_presence::ProfilePresence::default()
    );
    settings.profile_presence.mode = crate::profile_presence::PresenceMode::DoNotDisturb;
    settings.profile_presence.status = "Играю с друзьями 🔥".into();
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(restored.profile_presence, settings.profile_presence);
    assert_eq!(
        restored.contact_profile().presence.status,
        "Играю с друзьями 🔥"
    );
}

#[test]
fn saved_presence_cannot_publish_game_activity_without_a_live_probe() {
    let settings: Settings = serde_json::from_str(
        r#"{"name":"Synthetic friend","profile_presence":{"activity":"Injected game"}}"#,
    )
    .unwrap();
    assert!(!settings.game_activity.enabled);
    assert!(settings.contact_profile().presence.activity.is_none());
}

#[test]
fn room_nicknames_survive_profile_reload_without_changing_global_name() {
    let settings: Settings = serde_json::from_str(
        r#"{"name":"Общее имя","room_nicknames":{"room-a":"Костёр","room-b":"Игра"}}"#,
    )
    .unwrap();
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(restored.room_display_name(Some("room-a")), "Костёр");
    assert_eq!(restored.room_display_name(Some("room-b")), "Игра");
    assert_eq!(restored.room_display_name(Some("room-c")), "Общее имя");
    assert_eq!(restored.room_display_name(None), "Общее имя");
    assert_eq!(restored.name, "Общее имя");
}

#[test]
#[ignore = "Explicit synthetic call grid; no microphone, screen capture or room connection"]
fn call_tile_layout_ui_fixture() -> anyhow::Result<()> {
    use eframe::egui;
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::DataPaths::initialize()?;
    let profile_path = paths.settings.join("settings.json");
    let loaded = load_settings(&paths.settings)?;
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    struct GridFixture(super::Campfire);
    impl eframe::App for GridFixture {
        fn ui(&mut self, interface: &mut egui::Ui, _: &mut eframe::Frame) {
            egui::CentralPanel::default().show(interface, |interface| {
                interface.label("Проверка плиток: правая кнопка — закрепить и переместить. Двойной щелчок по трансляции — увеличить. Нажмите статистику: синтетические счётчики должны показывать 120 кадров, 8 замен и 2 ошибки.");
                interface.checkbox(&mut self.0.settings.only_streams, "Только трансляции");
                if interface.button("Показать все").clicked() { self.0.focus = None; }
                let size = interface.available_size();
                self.0.draw_call_stage(interface, size);
            });
            self.0.apply_actions(interface.ctx());
        }
        fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
            self.0.save_settings();
        }
    }
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default()
            .with_title("Campfire — проверка плиток")
            .with_inner_size([1050.0, 700.0]),
        event_loop_builder: Some(Box::new(crate::configure_test_event_loop)),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation_context| {
            let mut app = super::Campfire::new(creation_context, paths, loaded, preferences);
            app.room.id = Some("call-layout-fixture".into());
            app.room.members = (1..=3)
                .map(|index| crate::networking::room::Member {
                    structured_calls: true,
                    name: format!("Участник {index}"),
                    address: iroh::EndpointAddr::new(
                        iroh::SecretKey::from_bytes(&[index; 32]).public(),
                    ),
                    presence: crate::networking::room::Presence {
                        voice: true,
                        sharing: index < 3,
                        ..Default::default()
                    },
                    contact: None,
                })
                .collect();
            for member in &app.room.members {
                if member.presence.sharing {
                    let player = crate::media::video::Player::new();
                    let statistics = &player.stats;
                    use std::sync::atomic::Ordering;
                    statistics.record_frame(3840, 2160);
                    statistics.frames.store(120, Ordering::Relaxed);
                    statistics.presentation_skipped.store(8, Ordering::Relaxed);
                    statistics.decode_errors.store(2, Ordering::Relaxed);
                    app.players.insert(member.address.id.to_string(), player);
                }
            }
            Ok(Box::new(GridFixture(app)))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Native fixture: {error}"))?;
    let restored = load_settings(profile_path.parent().unwrap())?;
    anyhow::ensure!(
        restored
            .value
            .call_layouts
            .contains_key("call-layout-fixture"),
        "Arrange or pin a tile before closing"
    );
    Ok(())
}

#[test]
#[ignore = "Explicit synthetic admission GUI fixture; loopback only, no microphone"]
fn admission_controls_ui_fixture() -> anyhow::Result<()> {
    run_admission_fixture(false)
}

#[test]
#[ignore = "Explicit signed invitation GUI fixture; loopback only, no microphone"]
fn expiring_invitations_ui_fixture() -> anyhow::Result<()> {
    run_admission_fixture(true)
}

fn run_admission_fixture(require_new_invitation: bool) -> anyhow::Result<()> {
    use crate::networking::room::{self, Command, Event};
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };
    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::DataPaths::initialize()?;
    let profile_path = paths.settings.join("settings.json");
    let host = room::start(
        paths.settings.clone(),
        "Проверка создателя".into(),
        None,
        true,
    );
    let (invite, own_id) = loop {
        if let Event::Ready { invite, own_id } =
            host.events.recv_timeout(Duration::from_secs(10))?
        {
            break (invite, own_id);
        }
    };
    let room_id = invite.room_id();
    let approved_path = paths
        .settings
        .join("RoomAdmission")
        .join(format!("{room_id}.approved.json"));
    let guest_root = paths.settings.join("AdmissionFixture");
    std::fs::create_dir_all(guest_root.join("first"))?;
    std::fs::create_dir_all(guest_root.join("second"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let guest_invite = invite.clone();
    let worker = std::thread::spawn(
        move || -> anyhow::Result<(iroh::PublicKey, iroh::PublicKey, bool, bool)> {
            let first = room::start(
                guest_root.join("first"),
                "Разрешить: проверка допуска".into(),
                Some(guest_invite.clone()),
                true,
            );
            let mut first_key = None;
            let mut joined = false;
            while !stopping.load(Ordering::Relaxed) && !joined {
                match first.events.recv_timeout(Duration::from_millis(100)) {
                    Ok(Event::Ready { own_id, .. }) => {
                        first_key = Some(own_id.parse::<iroh::PublicKey>()?)
                    }
                    Ok(Event::Members(members)) if members.len() == 2 => joined = true,
                    _ => {}
                }
            }
            anyhow::ensure!(joined, "Approve the first fixture identity before closing");
            first.commands.blocking_send(Command::Text {
                channel: crate::chat::channels::TextChannel::General,
                text: "Одобрение работает: сообщение от принятого участника".into(),
                media: None,
                reply_to: None,
            })?;
            let second = room::start(
                guest_root.join("second"),
                "Отклонить: проверка допуска".into(),
                Some(guest_invite),
                true,
            );
            let mut second_key = None;
            let mut rejected = false;
            let mut invitation_updated = false;
            while !stopping.load(Ordering::Relaxed) {
                while let Ok(event) = first.events.try_recv() {
                    if let Event::InvitationUpdated(invite) = event
                        && invite.validity.expires_at - invite.validity.issued_at == 3600
                    {
                        invitation_updated = true;
                    }
                }
                match second.events.recv_timeout(Duration::from_millis(100)) {
                    Ok(Event::Ready { own_id, .. }) => {
                        second_key = Some(own_id.parse::<iroh::PublicKey>()?)
                    }
                    Ok(Event::Status(status)) if status.contains("Вход не подтверждён") => {
                        rejected = true
                    }
                    Ok(Event::Members(members)) if members.len() > 1 => {
                        anyhow::bail!("The second fixture identity must be rejected")
                    }
                    _ => {}
                }
            }
            Ok((
                first_key.unwrap(),
                second_key.unwrap(),
                rejected,
                invitation_updated,
            ))
        },
    );
    let mut loaded = load_settings(&paths.settings)?;
    loaded.value.last_invite.clear();
    loaded.value.close_to_tray = false;
    loaded.value.approve_room_invites_automatically = false;
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let options = eframe::NativeOptions {
        persist_window: false,
        persistence_path: Some(paths.settings.join("interface.ron")),
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Campfire — проверка допуска")
            .with_inner_size([1380.0, 900.0]),
        event_loop_builder: Some(Box::new(crate::configure_test_event_loop)),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation_context| {
            let mut app = super::Campfire::new(creation_context, paths, loaded, preferences);
            app.room.handle = Some(host);
            app.room.id = Some(room_id);
            app.room.own_id = own_id;
            app.room.name = "Проверка допуска".into();
            app.room.invite_output = invite.encode().unwrap();
            app.friends_page = false;
            Ok(Box::new(app))
        }),
    );
    stop.store(true, Ordering::Relaxed);
    let outcome = worker
        .join()
        .map_err(|_| anyhow::anyhow!("Admission fixture worker failed"))?;
    result.map_err(|error| anyhow::anyhow!("Native fixture: {error}"))?;
    let (first_key, second_key, rejected, invitation_updated) = outcome?;
    let approved: std::collections::BTreeSet<iroh::PublicKey> =
        serde_json::from_slice(&std::fs::read(approved_path)?)?;
    anyhow::ensure!(
        approved.contains(&first_key) && !approved.contains(&second_key) && rejected,
        "Complete both approve and reject actions before closing"
    );
    if require_new_invitation {
        let settings: Settings = serde_json::from_slice(&std::fs::read(profile_path)?)?;
        let invitation = room::Invite::parse(&settings.last_invite)?;
        anyhow::ensure!(
            invitation_updated
                && !invitation.is_expired()
                && invitation.validity.expires_at - invitation.validity.issued_at == 3600,
            "Create a one-hour invitation and wait for its updated deadline before closing"
        );
    }
    Ok(())
}

#[test]
fn profiles_without_interface_scale_keep_windows_scaling() {
    let settings: Settings = serde_json::from_str(r#"{"schema_version":1}"#).unwrap();
    assert_eq!(
        serde_json::to_value(settings).unwrap()["interface_scale_percent"],
        100
    );
}

#[test]
fn future_profile_with_changed_field_type_is_never_replaced() {
    let directory = crate::storage::test_fixture_root().join(format!(
        "future-profile-{}",
        crate::networking::room::random_id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("settings.json");
    let original = br#"{"schema_version":999,"name":{"changed":"type"}}"#;
    std::fs::write(&path, original).unwrap();
    assert!(load_settings(&directory).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(!directory.join("Recovery").exists());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn legacy_profile_keeps_unknown_fields_when_saved() {
    let directory = crate::storage::test_fixture_root().join(format!(
        "legacy-profile-{}",
        crate::networking::room::random_id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("settings.json");
    std::fs::write(&path, br#"{"name":"Legacy","extension":{"enabled":true}}"#).unwrap();
    let loaded = load_settings(&directory).unwrap();
    assert_eq!(loaded.value.schema_version, super::SETTINGS_SCHEMA_VERSION);
    assert_eq!(loaded.value.name, "Legacy");
    assert_eq!(loaded.value.microphone_gain_percent, 100);
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(value["schema_version"], super::SETTINGS_SCHEMA_VERSION);
    assert_eq!(value["extension"]["enabled"], true);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn background_calls_require_an_explicit_profile_setting() {
    let legacy: Settings = serde_json::from_str("{}").unwrap();
    assert!(!legacy.close_to_tray);
    let opted_in: Settings = serde_json::from_str(r#"{"close_to_tray":true}"#).unwrap();
    assert!(opted_in.close_to_tray);
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&opted_in).unwrap()).unwrap();
    assert!(restored.close_to_tray);
}
#[test]
fn saved_audio_gains_survive_profile_reload_and_rename() {
    let directory = crate::storage::DataPaths::initialize()
        .unwrap()
        .settings
        .join(format!(
            "audio-gain-{}",
            crate::networking::room::random_id()
        ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("settings.json");
    let mut settings = Settings::default();
    assert_eq!(settings.microphone_gain_percent, 100);
    settings.voice_volumes.insert("alice-key".into(), 200);
    settings.voice_volumes.insert("bob-key".into(), 35);
    settings.microphone_gain_percent = 1000;
    settings.name = "Renamed profile".into();
    crate::storage::save_json(&path, &settings).unwrap();
    let restored = load_settings(&directory).unwrap().value;
    assert_eq!(restored.voice_volumes["alice-key"], 200);
    assert_eq!(restored.voice_volumes["bob-key"], 35);
    assert_eq!(restored.microphone_gain_percent, 1000);
    assert_eq!(restored.voice_volumes.get("new-friend"), None);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn readable_setting_names_preserve_existing_profile_keys() {
    let legacy = serde_json::json!({"name": "Test", "screen_fps": 30, "screen_mbps": 25});
    let settings: Settings = serde_json::from_value(legacy).unwrap();
    assert_eq!(settings.screen_resolution, super::ShareResolution::Original);
    assert_eq!(settings.screen_frames_per_second, 30);
    assert_eq!(settings.screen_megabits_per_second, 25);
    let serialized = serde_json::to_value(settings).unwrap();
    assert_eq!(serialized["screen_fps"], 30);
    assert_eq!(serialized["screen_mbps"], 25);
    assert!(serialized.get("screen_frames_per_second").is_none());
}

#[test]
fn screen_bitrate_floor_defaults_to_forty_and_preserves_lower_legacy_manual_caps() {
    for (profile, floor, ceiling) in [
        (serde_json::json!({}), 40, None),
        (serde_json::json!({"screen_mbps": 12}), 40, None),
        (
            serde_json::json!({"screen_automatic_bitrate": false, "screen_mbps": 12}),
            12,
            Some(12),
        ),
        (serde_json::json!({"screen_minimum_mbps": 0}), 0, None),
        (serde_json::json!({"screen_minimum_mbps": 300}), 100, None),
        (
            serde_json::json!({"screen_minimum_mbps": 25, "screen_mbps": 70, "screen_automatic_bitrate": false}),
            25,
            Some(70),
        ),
    ] {
        let mut settings: Settings = serde_json::from_value(profile).unwrap();
        settings.normalize_screen_bitrate();
        let restored: Settings =
            serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
        assert_eq!(restored.screen_minimum_mbps, floor);
        assert_eq!(restored.screen_bitrate_limit(), ceiling);
    }
}

#[test]
fn manual_slider_bounds_stop_at_each_other_and_keep_the_saved_ceiling() {
    let mut settings = Settings {
        screen_minimum_mbps: 70,
        ..Default::default()
    };
    assert_eq!(settings.screen_floor_range(), 0..=100);
    settings.screen_automatic_bitrate = Some(false);
    settings.normalize_screen_bitrate();
    assert_eq!(settings.screen_bitrate_limit(), Some(40));
    assert_eq!(settings.screen_minimum_mbps, 40);
    assert_eq!(settings.screen_floor_range(), 0..=40);
    assert_eq!(settings.screen_ceiling_range(), 40..=100);
    settings.screen_minimum_mbps = 18;
    assert_eq!(settings.screen_ceiling_range(), 18..=100);
    assert_eq!(settings.screen_bitrate_limit(), Some(40));
    settings.screen_automatic_bitrate = Some(true);
    assert_eq!(settings.screen_floor_range(), 0..=100);
    assert_eq!(settings.screen_minimum_mbps, 18);
}

#[test]
fn manual_screen_bitrate_requires_an_explicit_choice() {
    assert_eq!(Settings::default().screen_bitrate_limit(), None);
    for (profile, expected) in [
        (serde_json::json!({}), None),
        (serde_json::json!({"screen_mbps":40}), None),
        (serde_json::json!({"screen_mbps":63}), None),
        (
            serde_json::json!({"screen_mbps":63, "screen_automatic_bitrate":null}),
            None,
        ),
        (
            serde_json::json!({"screen_mbps":63, "screen_automatic_bitrate":false}),
            Some(63),
        ),
        (
            serde_json::json!({"screen_mbps":40, "screen_automatic_bitrate":false}),
            Some(40),
        ),
        (
            serde_json::json!({"screen_mbps":63, "screen_automatic_bitrate":true}),
            None,
        ),
    ] {
        let manual_mbps = profile["screen_mbps"].as_u64().unwrap_or(40);
        let settings: Settings = serde_json::from_value(profile).unwrap();
        assert_eq!(u64::from(settings.screen_megabits_per_second), manual_mbps);
        assert_eq!(settings.screen_bitrate_limit(), expected);
        let restored: Settings =
            serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
        assert_eq!(restored.screen_bitrate_limit(), expected);
        assert_eq!(
            restored.screen_megabits_per_second,
            settings.screen_megabits_per_second
        );
    }
}

#[test]
fn screen_resolution_is_saved_in_the_profile() {
    let settings = Settings {
        screen_resolution: super::ShareResolution::FullHd,
        ..Settings::default()
    };
    let serialized = serde_json::to_value(settings).unwrap();
    assert_eq!(serialized["screen_resolution"], "full_hd");
    let restored: Settings = serde_json::from_value(serialized).unwrap();
    assert_eq!(restored.screen_resolution, super::ShareResolution::FullHd);
}

#[test]
fn microphone_effects_default_to_off_and_round_trip() {
    let mut settings: Settings = serde_json::from_str(r#"{"schema_version":1}"#).unwrap();
    assert_eq!(settings.noise_suppression, super::NoiseSuppression::Off);
    assert!(!settings.automatic_gain);
    settings.noise_suppression = super::NoiseSuppression::High;
    settings.automatic_gain = true;
    let saved = serde_json::to_vec(&settings).unwrap();
    let loaded: Settings = serde_json::from_slice(&saved).unwrap();
    assert_eq!(loaded.noise_suppression, super::NoiseSuppression::High);
    assert!(loaded.automatic_gain);
}
#[test]
fn network_mode_survives_reload_and_unknown_modes_do_not_enable_external_services() {
    use crate::networking::mode::NetworkMode;
    let defaults: super::Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(defaults.network_mode, NetworkMode::Internet);
    let settings: super::Settings =
        serde_json::from_value(serde_json::json!({"network_mode":"local_network"})).unwrap();
    let restored: super::Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(restored.network_mode, NetworkMode::LocalNetwork);
    let unknown: super::Settings =
        serde_json::from_value(serde_json::json!({"network_mode":"future_private_mode"})).unwrap();
    assert_eq!(unknown.network_mode, NetworkMode::LocalNetwork);
}

#[test]
fn a_new_profile_publishes_its_schema_before_network_startup() -> anyhow::Result<()> {
    let directory = crate::storage::test_fixture_root().join(format!(
        "new-profile-{}",
        crate::networking::room::random_id()
    ));
    std::fs::create_dir_all(&directory)?;
    let loaded = load_settings(&directory)?;
    assert_eq!(loaded.value.schema_version, super::SETTINGS_SCHEMA_VERSION);
    for filename in ["settings.json", "settings.backup.json"] {
        let settings: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join(filename))?)?;
        assert_eq!(settings["schema_version"], super::SETTINGS_SCHEMA_VERSION);
    }
    std::fs::remove_dir_all(directory)?;
    Ok(())
}

#[test]
fn recovering_an_old_backup_cannot_remove_the_published_schema_guard() -> anyhow::Result<()> {
    let directory = crate::storage::DataPaths::initialize()?
        .settings
        .join(format!(
            "schema-recovery-{}",
            crate::networking::room::random_id()
        ));
    std::fs::create_dir_all(&directory)?;
    std::fs::write(
        directory.join("settings.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_version":super::SETTINGS_SCHEMA_VERSION,"name":{"invalid":"type"}
        }))?,
    )?;
    std::fs::write(
        directory.join("settings.backup.json"),
        br#"{"schema_version":1,"name":"Recovered","extension":{"keep":true}}"#,
    )?;
    let loaded = load_settings(&directory)?;
    assert!(loaded.notice.is_some());
    assert_eq!(loaded.value.name, "Recovered");
    for filename in ["settings.json", "settings.backup.json"] {
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join(filename))?)?;
        assert_eq!(value["schema_version"], super::SETTINGS_SCHEMA_VERSION);
        assert_eq!(value["extension"]["keep"], true);
    }
    std::fs::remove_dir_all(directory)?;
    Ok(())
}
