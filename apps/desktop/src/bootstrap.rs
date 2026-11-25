#[cfg(test)]
use crate::{app, ui};
use crate::{
    build_info, desktop_integration, media, portable_update, profile_import, profile_keys,
    profile_settings, storage,
};
use campfire_application::profile::{Language, Preferences};
use std::path::Path;

pub(crate) fn run() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == "--build-info")
    {
        println!("{}", build_info::MANIFEST);
        return;
    }
    if media::codec_process::is_worker() {
        std::process::exit(if media::codec_process::serve().is_ok() {
            0
        } else {
            1
        });
    }
    if let Err(error) = launch() {
        eprintln!("Campfire: {error:#}");
        let command = std::env::args_os().nth(1);
        if !matches!(
            command.as_deref().and_then(|argument| argument.to_str()),
            Some("--create-update-key" | "--sign-portable-update")
        ) {
            let _ = rfd::MessageDialog::new()
                .set_title("Campfire — ошибка")
                .set_description(format!("{error:#}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
        std::process::exit(1);
    }
}

fn launch() -> anyhow::Result<()> {
    if portable_update::run_command()? {
        return Ok(());
    }
    let Some(_session_instance) = desktop_integration::InstanceGuard::acquire()? else {
        return Ok(());
    };
    let paths = storage::initialize()?;
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
    {
        Some("--iced-profile") => run_iced_profile(paths),
        _ => run_iced_main(paths),
    }
}

#[cfg(test)]
pub(crate) fn run_interface(paths: storage::DataPaths) -> anyhow::Result<()> {
    let _instance_lock = paths.lock_instance()?;
    let loaded_settings = load_profile(&paths.settings)?;
    let window_preferences = ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let options = eframe::NativeOptions {
        persist_window: false,
        persistence_path: Some(paths.settings.join("interface.ron")),
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Campfire")
            .with_drag_and_drop(true)
            .with_maximized(window_preferences.is_maximized())
            .with_icon(std::sync::Arc::new(eframe::egui::IconData {
                rgba: include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../assets/Campfire.rgba"
                ))
                .to_vec(),
                width: 64,
                height: 64,
            }))
            .with_inner_size([1380.0, 900.0])
            .with_min_inner_size([1000.0, 650.0]),
        ..Default::default()
    };
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(configure_test_event_loop)),
        ..options
    };
    eframe::run_native(
        "Campfire",
        options,
        Box::new(move |creation_context| {
            let services = desktop_services(&paths, creation_context);
            Ok(Box::new(app::Campfire::with_services(
                creation_context,
                paths,
                loaded_settings,
                window_preferences,
                services,
            )))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Не удалось открыть окно: {error}"))
}

#[cfg(test)]
pub(crate) fn desktop_services(
    paths: &storage::DataPaths,
    creation: &eframe::CreationContext<'_>,
) -> app::Services {
    app::Services {
        video_presentation: crate::media::video_gl::VideoPresentation::new(creation),
        encoders: Default::default(),
        decoders: Default::default(),
        device_catalog: crate::media::device_catalog::DesktopDeviceCatalog,
        capture_catalog: crate::media::screen::DesktopCaptureCatalog,
        history: crate::history::start(paths.chats.clone()),
        retention_settings: Box::new(crate::history::retention::JsonRetentionSettings(
            paths.settings.clone(),
        )),
        start_contacts: crate::networking::desktop::start_contacts,
    }
}

#[cfg(test)]
pub(crate) fn configure_test_event_loop(
    builder: &mut winit::event_loop::EventLoopBuilder<eframe::UserEvent>,
) {
    #[cfg(windows)]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        builder.with_any_thread(true);
    }
    #[cfg(target_os = "linux")]
    {
        use winit::platform::{wayland::EventLoopBuilderExtWayland, x11::EventLoopBuilderExtX11};
        EventLoopBuilderExtX11::with_any_thread(builder, true);
        EventLoopBuilderExtWayland::with_any_thread(builder, true);
    }
}

fn load_profile(
    directory: &Path,
) -> anyhow::Result<storage::LoadedJson<profile_settings::Settings>> {
    profile_keys::resume(directory)?;
    let restored_profile = profile_import::apply_pending(directory)?;
    let mut loaded_settings = profile_settings::load(directory)?;
    match restored_profile {
        profile_import::ImportOutcome::Restored => loaded_settings.notice = Some("Профиль восстановлен из резервной копии. Прежние настройки и ключи сохранены в Settings/Recovery.".into()),
        profile_import::ImportOutcome::KeptCurrent(notice) => loaded_settings.notice = Some(notice),
        profile_import::ImportOutcome::Idle => {}
    }
    Ok(loaded_settings)
}

fn run_iced_profile(paths: storage::DataPaths) -> anyhow::Result<()> {
    let _instance_lock = paths.lock_instance()?;
    let loaded = load_profile(&paths.settings)?;
    campfire_presentation::run_profile_editor(
        editor_preferences(&loaded.value),
        profile_settings::JsonProfileStore(paths.settings),
        profile_copy(),
        loaded.notice,
        iced_activation(),
    )
    .map_err(|error| anyhow::anyhow!("Не удалось открыть редактор профиля: {error}"))
}

fn editor_preferences(settings: &profile_settings::Settings) -> Preferences {
    Preferences {
        name: settings.name.clone(),
        language: match settings.interface_language.as_str() {
            "en" => Language::English,
            _ => Language::Russian,
        },
    }
}

fn profile_copy() -> [campfire_presentation::ProfileCopy; 2] {
    use crate::localization::{self, tr};
    [Language::Russian, Language::English].map(|language| {
        localization::select(language.code());
        campfire_presentation::ProfileCopy {
            title: tr!(profile),
            name: tr!(campfire_name),
            name_placeholder: tr!(enter_your_name),
            language: tr!(interface_language),
            save: tr!(save),
            saved: tr!(profile_settings_saved),
            save_failed: tr!(could_not_save_settings),
        }
    })
}

fn run_iced_main(paths: storage::DataPaths) -> anyhow::Result<()> {
    use campfire_presentation::{MainWindowSetup, SavedRoom};

    let _profile_lock = paths.lock_instance()?;
    let mut loaded = load_profile(&paths.settings)?;
    #[cfg(not(test))]
    portable_update::remove_installer(&paths.root);
    crate::localization::select(&loaded.value.interface_language);
    loaded
        .value
        .fill_missing_steam_profile(crate::steam::local_profile);
    let saved = loaded
        .value
        .rooms
        .iter()
        .map(|room| SavedRoom {
            id: room.id.clone(),
            title: room.name.clone(),
        })
        .collect();
    let history = crate::history::start(paths.chats.clone());
    let setup = MainWindowSetup {
        saved,
        notice: loaded.notice,
        preferences: editor_preferences(&loaded.value),
        profile_copy: profile_copy(),
        copy_for_language: main_window_copy,
        build_information: build_info::information,
        history_search: Box::new(crate::history::iced_search::DesktopHistorySearch::new(
            history.clone(),
        )),
    };
    let report_exporter = build_info::ReportExport::new(paths.settings.clone());
    let workspace =
        crate::networking::room_workspace::DesktopRoomWorkspace::new(paths, loaded.value, history)?;
    campfire_presentation::run_main_window(
        workspace,
        report_exporter,
        setup,
        iced_activation(),
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/Campfire.rgba"
        )),
    )
    .map_err(|error| anyhow::anyhow!("Не удалось открыть окно Campfire на Iced: {error}"))
}

fn main_window_copy(language: Language) -> campfire_presentation::MainWindowCopy {
    use crate::localization::{self, tr};
    use campfire_presentation::{
        BuildInformationCopy, MainWindowCopy, RoomEntryCopy, SettingsCopy, VoiceCopy,
    };

    localization::select(language.code());
    MainWindowCopy {
        rooms: tr!(rooms),
        room_entry: RoomEntryCopy {
            add_room: tr!(add_a_room),
            create_tab: tr!(create),
            join_tab: tr!(use_an_invite),
            room_name: tr!(room_name),
            room_name_example: tr!(for_example_campfire_evening),
            create_room_hint: tr!(anyone_with_a_valid_invite_can_join_automatically),
            invitation_label: tr!(invite),
            invite: tr!(paste_a_campfire_invite),
            create: tr!(create_room),
            join: tr!(join_room),
            cancel: tr!(cancel),
        },
        leave: tr!(leave_room),
        cancel: tr!(cancel),
        copy_invite: tr!(copy_invite),
        choose_room: tr!(create_a_room_or_join_with_an_invite),
        opening: tr!(connecting_to_room),
        members: |count| tr!(members, count),
        no_messages: tr!(no_messages_yet),
        write_message: tr!(message),
        send: tr!(send),
        you: tr!(you_2),
        channels: [tr!(general), tr!(games), tr!(media)],
        voice: VoiceCopy {
            voice: tr!(voice),
            channels: [tr!(general), tr!(games), tr!(chill)],
            leave: tr!(leave_call),
            microphone: tr!(microphone),
            sound: tr!(sound),
        },
        settings: SettingsCopy {
            profile: tr!(profile),
            close: tr!(close),
            build: BuildInformationCopy {
                title: tr!(build_information),
                commit: |revision| tr!(commit, revision),
                modified_checkout: tr!(tracked_git_files_were_modified_at_build_time),
                unknown_checkout: tr!(the_state_of_tracked_git_files_is_unknown),
                unknown: tr!(unknown),
                platform: |target, profile| tr!(platform, target, profile),
                dependencies: tr!(build_dependencies),
                inventory_scope: tr!(cargo_lock_also_lists_build_and_test_tools_and),
                previous: tr!(previous),
                next: tr!(next),
                save: tr!(save_build_information),
                saved: tr!(build_information_saved),
                save_failed: tr!(build_information_save_failed),
                close: tr!(close),
            },
        },
        room_error: room_workspace_error,
        chat_actions: chat_actions_copy(),
        reactions: reactions_copy(),
        files: room_files_copy(),
        contacts: contacts_copy(),
        history_search: history_search_copy(),
    }
}

fn chat_actions_copy() -> campfire_presentation::ChatActionsCopy {
    use crate::localization::tr;
    use campfire_application::chat::room_actions::ChatActionError;

    campfire_presentation::ChatActionsCopy {
        reply: tr!(reply),
        edit: tr!(edit_message),
        delete: tr!(delete_message),
        delete_notice: tr!(a_deletion_marker_will_replace_the_message_this_action),
        pin: tr!(pin_for_myself),
        unpin: tr!(remove_my_pin),
        pinned: tr!(pinned_messages),
        save: tr!(save),
        cancel: tr!(cancel),
        close: tr!(close),
        no_pins: tr!(no_messages_yet),
        shared: tr!(shared),
        mine: tr!(mine),
        pin_for_room: tr!(pin_for_room),
        unpin_for_room: tr!(unpin),
        no_shared_pins: tr!(no_shared_pins_yet),
        shared_hint: tr!(the_room_owner_manages_shared_pins_original_messages_come),
        error: |error| match error {
            ChatActionError::Queue(_) => tr!(the_send_queue_is_unavailable_you_can_retry).into(),
            ChatActionError::NotConnected => tr!(join_a_room_first).into(),
            ChatActionError::Unavailable => {
                tr!(message_was_deleted_or_is_missing_from_local_history).into()
            }
            ChatActionError::InvalidChange => tr!(iced_chat_change_invalid).into(),
            ChatActionError::PinPermission => {
                tr!(the_room_owner_manages_shared_pins_original_messages_come).into()
            }
            ChatActionError::Persist => tr!(iced_chat_change_failed).into(),
        },
    }
}

fn contacts_copy() -> campfire_presentation::ContactsCopy {
    use crate::localization::tr;
    use campfire_application::contacts::Error;
    campfire_presentation::ContactsCopy {
        friends: tr!(friends),
        close: tr!(close),
        no_friends: tr!(no_friends_yet),
        direct_messages: tr!(direct_messages),
        choose_friend: tr!(iced_choose_contact),
        loading: tr!(reading_saved_history),
        no_messages: tr!(no_messages_yet),
        draft: tr!(direct_message),
        send: tr!(send),
        sending: tr!(sending),
        you: tr!(you_2),
        online: tr!(online),
        offline: tr!(offline),
        awaiting_delivery: tr!(awaiting_delivery),
        retry: tr!(retry),
        message_too_long: tr!(message_too_long),
        queue_unavailable: tr!(the_send_queue_is_unavailable_you_can_retry),
        history_failed: tr!(could_not_read_message_history),
        send_failed: tr!(message_failed_to_send_check_your_connection),
        older: tr!(older),
        newer: tr!(newer),
        add_friend: tr!(add_friend),
        friend_request: tr!(friend_request),
        incoming: tr!(incoming),
        outgoing: tr!(outgoing),
        accept: tr!(accept),
        decline: tr!(decline),
        cancel_request: tr!(cancel_request),
        remove_friend: tr!(remove_friend),
        block: tr!(block),
        unblock: tr!(unblock),
        cancel: tr!(cancel),
        remove_title: tr!(remove_friend_2),
        block_title: tr!(block_contact),
        remove_hint: tr!(direct_calls_and_status_sharing_will_stop_becoming_friends),
        block_hint: tr!(friend_requests_and_direct_calls_from_this_key_will),
        preservation_hint: tr!(history_and_files_are_kept_messages_and_voice_in),
        room_member_key: tr!(room_member_key),
        contact_key: tr!(contact_key),
        saved_room: tr!(saved_room),
        waiting_for_room: tr!(request_saved_both_members_must_join_the_original_room),
        open_room: tr!(open_room),
        management_saved: tr!(profile_settings_saved),
        blocked_contacts: |count| tr!(blocked_contacts, count),
        requests: |count| tr!(requests, count),
        management_error: |error| match error {
            Error::Queue(_) => tr!(the_send_queue_is_unavailable_you_can_retry),
            Error::ContactUnavailable => tr!(iced_contact_unavailable),
            Error::InvalidMessage => tr!(message_too_long),
            Error::ReadHistory => tr!(could_not_read_message_history),
            Error::Send => tr!(message_failed_to_send_check_your_connection),
            Error::NotInOriginalRoom => tr!(both_members_must_be_in_the_original_room_to),
            Error::Blocked => tr!(contact_blocked),
            Error::AlreadyFriend => tr!(this_contact_key_is_already_saved_verify_the_profile),
            Error::RequestUnavailable => tr!(request_already_handled),
            Error::ContactConnecting => tr!(the_member_s_contact_is_still_connecting),
            Error::Save => tr!(could_not_save_settings),
        },
    }
}

fn reactions_copy() -> campfire_presentation::ReactionCopy {
    use crate::localization::tr;
    use campfire_application::chat::room_reactions::ReactionError;
    campfire_presentation::ReactionCopy {
        add: tr!(add_reaction),
        labels: [
            tr!(iced_reaction_like),
            tr!(iced_reaction_heart),
            tr!(iced_reaction_laugh),
            tr!(iced_reaction_surprise),
            tr!(iced_reaction_sad),
            tr!(iced_reaction_fire),
        ],
        error: |error| match error {
            ReactionError::Queue(_) => tr!(could_not_send_the_reaction_try_again),
            ReactionError::Unavailable => tr!(this_message_is_unavailable_for_reactions),
            ReactionError::HistoryUnavailable => {
                tr!(reaction_history_is_unavailable_the_existing_file_was_kept)
            }
            ReactionError::Persist => tr!(could_not_save_the_reaction_showing_the_last_saved),
        },
    }
}

fn room_files_copy() -> campfire_presentation::RoomFilesCopy {
    use crate::localization::tr;
    use campfire_application::chat::room_files::FileError;
    campfire_presentation::RoomFilesCopy {
        attach: tr!(attach_a_file),
        title: tr!(send_files),
        room_files: tr!(room_attachments),
        close: tr!(close),
        cancel: tr!(cancel),
        send: tr!(send),
        remove: tr!(remove),
        caption: tr!(add_a_message_to_the_files),
        query: tr!(file_name_or_sender),
        find: tr!(refresh),
        previous: tr!(previous),
        next: tr!(next),
        no_files: tr!(no_attachments_match_your_search),
        loading: tr!(reading_saved_history),
        download: tr!(download),
        retry: tr!(retry),
        reveal: tr!(show_in_folder),
        verify: tr!(verify_integrity),
        downloaded: tr!(file_downloaded),
        verified: tr!(iced_file_verified),
        queued: tr!(iced_file_queued),
        saving: tr!(saving_verified_file),
        cancelled: tr!(download_canceled),
        error: |error| match error {
            FileError::Queue(_) => tr!(the_send_queue_is_unavailable_you_can_retry).into(),
            FileError::Busy => tr!(iced_file_busy).into(),
            FileError::DestinationChanged => {
                tr!(the_room_or_channel_changed_sending_attachments_was_canceled).into()
            }
            FileError::NoFiles => tr!(choose_files_to_attach).into(),
            FileError::TooManyFiles => tr!(iced_files_too_many).into(),
            FileError::CaptionTooLong => tr!(message_too_long).into(),
            FileError::FileUnavailable => tr!(iced_file_unavailable).into(),
            FileError::ReadHistory => tr!(could_not_read_message_history).into(),
            FileError::OpenPicker => tr!(iced_file_picker_failed).into(),
            FileError::Prepare => tr!(could_not_prepare_attachment).into(),
            FileError::Download => tr!(iced_file_download_failed).into(),
            FileError::Verify => tr!(iced_file_verify_failed).into(),
            FileError::Reveal => tr!(iced_file_reveal_failed).into(),
        },
    }
}

fn history_search_copy() -> campfire_presentation::HistorySearchCopy {
    use crate::localization::tr;
    campfire_presentation::HistorySearchCopy {
        room: tr!(search_room_history),
        all_rooms: tr!(search_all_rooms),
        close: tr!(close),
        query: tr!(message_text_or_file_name),
        submit: tr!(refresh),
        filters: tr!(filters),
        author: tr!(author_name_or_id),
        from: tr!(from),
        to: tr!(to),
        all_messages: tr!(all_messages),
        with_files: tr!(with_files),
        without_files: tr!(without_files),
        hint: tr!(enter_search_terms_or_set_filters_to_search_messages),
        loading: tr!(reading_saved_history),
        no_results: tr!(no_results_found),
        newer: tr!(newer),
        older: tr!(older),
        saved_room: tr!(saved_room),
        back: tr!(back_to_results),
        context: tr!(show_context),
        message: tr!(message_3),
        invalid_date: tr!(enter_a_date_in_yyyy_mm_dd_format),
        invalid_range: tr!(the_start_date_must_be_on_or_before_the),
        start_failed: tr!(could_not_start_search),
        interrupted: tr!(search_interrupted),
        results: |total, page| tr!(results_page, total, page),
        skipped: |lines, files| tr!(corrupt_lines_skipped_files_unavailable, lines, files),
    }
}

fn room_workspace_error(error: &campfire_application::room::RoomError) -> String {
    use crate::localization::tr;
    use campfire_application::room::RoomError;
    match error {
        RoomError::Queue(_) => tr!(the_send_queue_is_unavailable_you_can_retry).into(),
        RoomError::InvalidTitle => tr!(enter_a_room_name).into(),
        RoomError::InvalidInvitation(_) => {
            tr!(invalid_invite_copy_the_full_campfire_invite_again).into()
        }
        RoomError::PrivateInvitation => tr!(iced_private_invitation).into(),
        RoomError::MissingSavedRoom => tr!(iced_saved_room_missing).into(),
        RoomError::NotConnected => tr!(join_a_room_first).into(),
        RoomError::EmptyMessage => tr!(message).into(),
        RoomError::MessageTooLong => tr!(message_too_long_shorten_it_or_send_it_as).into(),
        RoomError::ReplyUnavailable => tr!(could_not_select_the_original_message).into(),
        RoomError::AccessRevoked => tr!(the_room_owner_revoked_access_for_this_key).into(),
        RoomError::Disconnected => tr!(room_disconnected).into(),
        RoomError::Voice(message) => message.clone(),
        RoomError::PushToTalkUnavailable => tr!(iced_push_to_talk_unavailable).into(),
    }
}

fn iced_activation() -> campfire_presentation::WindowActivation {
    let native = desktop_integration::NativeActivation::default();
    #[cfg(windows)]
    {
        campfire_presentation::WindowActivation::new(native.clone()).with_attach(move |window| {
            if let Err(error) = native.attach(window) {
                eprintln!("Активация окна: {error:#}");
            }
        })
    }
    #[cfg(target_os = "linux")]
    {
        campfire_presentation::WindowActivation::new(native)
    }
}
