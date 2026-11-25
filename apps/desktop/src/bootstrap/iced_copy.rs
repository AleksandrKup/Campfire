//! Localized bindings supplied to the Iced presentation.

use super::settings_copy;
use campfire_application::profile::Language;

pub(super) fn profile_copy() -> [campfire_presentation::ProfileCopy; 2] {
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

pub(super) fn main_window_copy(language: Language) -> campfire_presentation::MainWindowCopy {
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
        invite_copied: tr!(invite_copied),
        room_menu: tr!(iced_room_menu),
        channel_list: tr!(channels),
        settings_menu: tr!(settings),
        choose_room: tr!(create_a_room_or_join_with_an_invite),
        opening: tr!(connecting_to_room),
        members: |count| tr!(members, count),
        no_messages: tr!(no_messages_yet),
        send: tr!(send),
        composer_placeholder: |channel| tr!(iced_channel_message, channel),
        participants_toggle: tr!(iced_room_participants),
        online: tr!(online),
        voice_join: tr!(iced_join_voice),
        dismiss_notice: tr!(close),
        room_attachments_short: tr!(attachments),
        room_pins_short: tr!(pins),
        message_deleted: tr!(message_deleted_2),
        channels: [tr!(general), tr!(games), tr!(media)],
        voice: VoiceCopy {
            channels: [tr!(general), tr!(games), tr!(chill)],
            leave: tr!(leave_call),
            microphone: tr!(microphone),
            sound: tr!(sound),
        },
        settings: SettingsCopy {
            title: tr!(settings),
            profile: tr!(profile),
            application: tr!(application),
            storage_title: tr!(storage_and_files),
            done: tr!(done),
            interface: interface_settings_copy(),
            avatar: settings_copy::avatar(),
            backup: settings_copy::backup(),
            network: settings_copy::network(),
            notifications: settings_copy::notifications(),
            retention: settings_copy::retention(),
            status: campfire_presentation::StatusCopy {
                title: tr!(status),
                modes: [tr!(online), tr!(away), tr!(do_not_disturb), tr!(invisible)],
                custom: tr!(custom_status),
                save: tr!(save),
                saved: tr!(profile_settings_saved),
                save_failed: tr!(could_not_save_settings),
            },
            voice: voice_settings_copy(),
            storage: storage_settings_copy(),
            licenses: campfire_presentation::LicenseNoticesCopy {
                title: tr!(library_and_font_licenses),
                search: tr!(iced_license_search),
                empty: tr!(no_results_found),
                choose_package: tr!(iced_license_choose_package),
                authors: tr!(iced_license_authors),
                packaged: tr!(iced_license_packaged),
                upstream: tr!(iced_license_upstream),
                reference: tr!(iced_license_reference),
                copy: tr!(copy),
                previous: tr!(previous),
                next: tr!(next),
                save: tr!(iced_license_export),
                saved: tr!(license_catalog_saved),
                save_failed: tr!(iced_license_export_failed),
                close: tr!(close),
            },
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

fn interface_settings_copy() -> campfire_presentation::InterfaceCopy {
    use crate::localization::tr;

    campfire_presentation::InterfaceCopy {
        title: tr!(appearance),
        theme: tr!(dark_theme),
        themes: [tr!(classic), tr!(black), tr!(slate)],
        accent: tr!(accent_color),
        accents: [tr!(campfire), tr!(blue), tr!(purple), tr!(mint), tr!(pink)],
        scale: tr!(scale),
        scale_hint: tr!(message_100_follows_the_system_display_scale),
        density: tr!(message_density),
        densities: [tr!(comfortable), tr!(compact)],
        density_hint: tr!(compact_mode_hides_avatars_and_reduces_spacing),
        save_failed: tr!(could_not_save_settings),
    }
}

fn voice_settings_copy() -> campfire_presentation::VoiceSettingsCopy {
    use crate::localization::tr;

    campfire_presentation::VoiceSettingsCopy {
        title: tr!(voice),
        input: tr!(microphone),
        output: tr!(headphones_or_speakers),
        default_device: tr!(default),
        refresh: tr!(refresh_devices),
        scanning: tr!(connecting_device),
        scan_failed: tr!(voice_device_scan_failed),
        gain: tr!(gain),
        echo: tr!(echo_cancellation),
        noise: tr!(noise_suppression),
        noise_levels: [tr!(off), tr!(low), tr!(medium), tr!(high)],
        automatic_gain: tr!(automatic_gain),
        activation: tr!(voice_level_activation),
        threshold: tr!(threshold_dbfs),
        release: tr!(release_delay),
        save: tr!(save),
        saving: tr!(waiting_to_be_saved),
        saved: tr!(profile_settings_saved),
        save_failed: tr!(could_not_save_settings),
        input_failed: tr!(voice_input_change_failed),
        output_failed: tr!(voice_output_change_failed),
        blocked_ptt: tr!(iced_push_to_talk_unavailable),
        disable_ptt: tr!(voice_disable_push_to_talk),
    }
}

fn storage_settings_copy() -> campfire_presentation::StorageCopy {
    use crate::localization::tr;
    use campfire_application::storage::Error;

    campfire_presentation::StorageCopy {
        intro: tr!(campfire_data_stored_next_to_the_executable),
        refresh: tr!(refresh_storage_usage),
        working: tr!(working_with_the_data_folder),
        categories: [
            tr!(chats),
            tr!(files),
            tr!(settings_and_application_data),
            tr!(other),
        ],
        category: |name, size, files| tr!(files_2, size, files, name = name),
        usage_hint: tr!(shown_sizes_are_logical_file_sizes_disk_usage_can),
        skipped: |count| {
            tr!(
                the_scan_reached_a_limit_or_encountered_inaccessible_paths,
                count
            )
        },
        copies: tr!(local_attachment_copies_largest_first),
        copies_hint: tr!(you_can_delete_selected_downloaded_or_partial_copies_storage),
        search: tr!(find_a_file_by_name_or_id),
        empty: tr!(no_matching_downloads_refresh_after_downloading_a_file),
        match_limit: tr!(showing_up_to_50_matches_narrow_the_search_to),
        delete: tr!(delete),
        delete_downloaded_confirm: tr!(delete_downloaded_copy),
        delete_partial_confirm: tr!(delete_partial_copy),
        delete_downloaded_note: tr!(
            deletion_is_permanent_the_message_remains_in_history_downloading
        ),
        delete_partial_note: tr!(deletion_is_permanent_downloading_again_starts_from_scratch_and),
        cancel: tr!(cancel),
        delete_copy: tr!(delete_local_copy),
        removed: |size| tr!(local_copy_deleted, size),
        partial: |id| tr!(iced_storage_partial_file, id),
        error: |error| match error {
            Error::Queue(_) => tr!(iced_file_busy),
            Error::Scan | Error::WorkerStopped => tr!(iced_storage_scan_failed),
            Error::Remove => tr!(iced_storage_remove_failed),
            Error::StaleCopy => tr!(iced_storage_stale_file),
        },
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
