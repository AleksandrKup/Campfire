//! Localized bindings supplied to the Iced presentation.

use super::settings_copy;
use campfire_application::profile::Language;

/// Returns the profile editor labels in language selection order.
pub fn profile_copy() -> [crate::ProfileCopy; 2] {
    use crate::localization::{self, tr};
    let previous = localization::current();
    let copy = [Language::Russian, Language::English].map(|language| {
        localization::select(language.code());
        crate::ProfileCopy {
            title: tr!(profile),
            name: tr!(campfire_name),
            name_placeholder: tr!(enter_your_name),
            language: tr!(interface_language),
            language_name: localization::LANGUAGE_NAMES[localization::current()],
            save: tr!(save),
            saved: tr!(profile_settings_saved),
            save_failed: tr!(could_not_save_settings),
        }
    });
    super::CURRENT.set(previous);
    copy
}

/// Selects the interface language and resolves the labels for the main window.
pub fn main_window_copy(language: Language) -> crate::MainWindowCopy {
    use crate::localization::{self, tr};
    use crate::{BuildInformationCopy, MainWindowCopy, RoomEntryCopy, SettingsCopy, VoiceCopy};

    localization::select(language.code());
    MainWindowCopy {
        startup_change_failed: tr!(iced_startup_change_failed),
        overlay: crate::OverlayCopy {
            title: tr!(campfire_game_overlay),
            overlay: tr!(game_overlay),
            enabled: tr!(show_call_participants_over_the_game),
            opacity: tr!(opacity),
            font_size: tr!(text_size),
            rows: tr!(visible_participants),
            reset_position: tr!(move_overlay_back_to_the_main_window),
            reset_hint: tr!(iced_overlay_position_hint),
            shortcuts: tr!(iced_global_shortcuts),
            shortcut_labels: super::shortcut_labels(),
            show_call_chat: tr!(show_call_chat),
            shortcut_issue: |copy, issue| {
                use campfire_application::desktop::shortcuts::ShortcutIssue::*;
                match issue {
                    InvalidBinding(action) => tr!(
                        iced_shortcut_invalid,
                        copy.shortcut_labels[*action as usize]
                    ),
                    ReservedForTalk(action) => tr!(
                        iced_shortcut_reserved,
                        copy.shortcut_labels[*action as usize]
                    ),
                    DuplicateBinding(action) => tr!(
                        iced_shortcut_duplicate,
                        copy.shortcut_labels[*action as usize]
                    ),
                    RegistrationFailed(action) => tr!(
                        iced_shortcut_registration_failed,
                        copy.shortcut_labels[*action as usize]
                    ),
                    NoNativeWindow => tr!(iced_shortcuts_no_window).into(),
                    WindowHookUnavailable => tr!(iced_shortcuts_window_hook_failed).into(),
                    BackendUnavailable => tr!(global_shortcuts_unavailable).into(),
                    PortalStartFailed => tr!(iced_shortcuts_portal_start_failed).into(),
                    PortalUnavailable => tr!(iced_shortcuts_portal_unavailable).into(),
                    PortalIncomplete => tr!(iced_shortcuts_portal_incomplete).into(),
                }
            },
            shortcut_hint: tr!(iced_overlay_shortcut_hint),
            retry: tr!(register_global_shortcuts_again),
            preview: tr!(adjust_position),
            preview_title: tr!(overlay_preview),
            done: tr!(done),
            save_error: tr!(could_not_save_settings),
            window_error: tr!(iced_overlay_window_error),
            microphone_sound: |muted, deafened| {
                let mic = if muted { tr!(off_2) } else { tr!(on_2) };
                let sound = if deafened { tr!(off_2) } else { tr!(on_2) };
                tr!(microphone_sound, mic, sound)
            },
            sound_off: tr!(sound_off),
            microphone_muted: tr!(microphone_muted_2),
            more: |hidden| tr!(more_participants, hidden = hidden),
            alone: tr!(you_are_the_only_person_in_voice_chat),
            channels: [tr!(general), tr!(games), tr!(chill)],
        },
        screen_share: screen_share_copy(),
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
        library: crate::main_window::LibraryCopy {
            all: tr!(library_all),
            favorites: tr!(library_favorites),
            find_room: tr!(library_find_room),
            find_friend: tr!(library_find_friend),
            no_rooms_found: tr!(library_no_rooms_found),
            no_friends_found: tr!(library_no_friends_found),
            add_favorite: tr!(library_add_favorite),
            remove_favorite: tr!(library_remove_favorite),
            remove_room: tr!(library_remove_room),
            leave_and_remove_room: tr!(library_leave_and_remove_room),
            room_removed: tr!(library_room_removed),
            save_failed: tr!(library_save_failed),
        },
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
        place_call: tr!(call),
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
        call: call_copy(),
        settings: SettingsCopy {
            title: tr!(settings),
            profile: tr!(profile),
            interface_tab: tr!(settings_tab_appearance),
            storage_title: tr!(storage_and_files),
            close: tr!(close),
            interface: interface_settings_copy(),
            avatar: settings_copy::avatar(),
            backup: settings_copy::backup(),
            network: settings_copy::network(),
            notifications: settings_copy::notifications(),
            retention: settings_copy::retention(),
            status: crate::StatusCopy {
                title: tr!(status),
                modes: [tr!(online), tr!(away), tr!(do_not_disturb), tr!(invisible)],
                custom: tr!(custom_status),
                save: tr!(save),
                saved: tr!(profile_settings_saved),
                save_failed: tr!(could_not_save_settings),
            },
            game_activity: crate::main_window::GameActivityCopy {
                title: tr!(game_activity_title),
                hidden: tr!(game_activity_hidden),
                steam: tr!(game_activity_steam),
                manual: tr!(game_activity_manual),
                choose: tr!(game_activity_choose),
                executable: tr!(game_activity_executable),
                name: tr!(game_activity_name),
                remove: tr!(game_activity_remove),
                save: tr!(save),
                saved: tr!(profile_settings_saved),
                failed: tr!(could_not_save_settings),
                waiting: tr!(game_activity_waiting),
                unavailable: tr!(game_activity_unavailable),
                invisible: tr!(game_activity_invisible),
                playing: |name| tr!(game_activity_playing, name = name),
            },
            voice: voice_settings_copy(),
            storage: storage_settings_copy(),
            licenses: crate::LicenseNoticesCopy {
                title: tr!(library_and_font_licenses),
                search: tr!(iced_license_search),
                empty: tr!(no_results_found),
                choose_package: tr!(iced_license_choose_package),
                authors: tr!(iced_license_authors),
                source_code: tr!(iced_license_source_code),
                packaged: tr!(iced_license_packaged),
                upstream: tr!(iced_license_upstream),
                reference: tr!(iced_license_reference),
                copy: tr!(copy),
                previous: tr!(previous),
                next: tr!(next),
                save: tr!(iced_license_export),
                saved: tr!(license_catalog_saved),
                save_failed: tr!(iced_license_export_failed),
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
            },
        },
        room_status: crate::RoomStatusCopy {
            error: room_workspace_error,
            notice: super::room_notice::text,
        },
        chat_actions: chat_actions_copy(),
        reactions: reactions_copy(),
        files: room_files_copy(),
        contacts: contacts_copy(),
        history_search: history_search_copy(),
    }
}

fn screen_share_copy() -> crate::ScreenShareCopy {
    use crate::localization::tr;
    use campfire_application::screen_share::Error;
    crate::ScreenShareCopy {
        title: tr!(share_screen),
        refresh: tr!(refresh),
        listing: tr!(iced_share_listing),
        preview: tr!(preview),
        previewing: tr!(getting_a_preview_frame),
        start: tr!(start_streaming),
        starting: tr!(iced_share_starting),
        stop: tr!(stop_sharing),
        change_source: tr!(change_source),
        change_title: tr!(change_stream_source),
        automatic_bitrate: tr!(adjust_video_bitrate_automatically),
        bitrate_limit: |limit| format!("{}: {limit}", tr!(maximum_mbps)),
        bitrate_floor: |floor| format!("{}: {floor}", tr!(minimum_mbps)),
        encoders: [
            tr!(iced_share_hardware),
            tr!(iced_share_software),
            tr!(iced_share_hevc),
            tr!(iced_share_codec_auto),
        ],
        audio: tr!(iced_share_audio),
        audio_sources: [
            tr!(iced_share_audio_follow),
            tr!(iced_share_audio_all),
            tr!(iced_share_audio_window),
        ],
        audio_application: tr!(iced_share_audio_application),
        audio_refresh: tr!(refresh_application_list),
        no_audio_applications: tr!(no_applications_are_playing_audio_start_playback_in_an),
        remote: tr!(iced_share_remote),
        monitor: tr!(iced_share_monitor),
        unmonitor: tr!(iced_share_unmonitor),
        muted: tr!(iced_share_mute),
        unmuted: tr!(iced_share_unmute),
        volume: |volume| format!("{volume}%"),
        sent: |video, viewers| {
            tr!(
                iced_share_sent,
                width = video.width,
                height = video.height,
                fps = video.frames_per_second,
                bitrate = format_args!("{:.1}", video.bits_per_second as f64 / 1_000_000.0),
                viewers = viewers,
            )
        },
        decoded: |video| {
            tr!(
                iced_share_decoded,
                width = video.width,
                height = video.height,
                fps = video.frames_per_second,
                bitrate = format_args!("{:.1}", video.bits_per_second as f64 / 1_000_000.0)
            )
        },
        source_rates: |rates| {
            let ms = |micros: Option<u32>| {
                micros.map_or_else(
                    || "—".to_string(),
                    |n| format!("{:.1}", f64::from(n) / 1_000.0),
                )
            };
            tr!(
                iced_share_source_stages,
                rates
                    .captured_fps
                    .map_or_else(|| "—".to_owned(), |fps| fps.to_string()),
                rates.encoded_fps,
                format_args!("{:.1}", rates.target_bps as f64 / 1_000_000.0),
                format_args!("{:.1}", rates.encoded_bps as f64 / 1_000_000.0),
                ms(rates.stages.capture_wait_us),
                ms(rates.stages.encode_us),
                ms(rates.stages.enqueue_wait_us)
            )
        },
        audio_drops: |capture, network| tr!(iced_share_audio_drops, capture, network),
        viewer_sample: |sample| {
            let p = sample.playback;
            let mut result = tr!(
                iced_share_viewer_stages,
                p.received_fps,
                p.decoded_fps,
                p.presented_fps
            );
            if let Some(recent) = p.recent {
                result.push('\n');
                result.push_str(&tr!(
                    iced_share_frame_gaps,
                    recent.replaced,
                    recent.longest_gap_ms
                ));
            }
            result.push('\n');
            result.push_str(&tr!(
                iced_share_playback_drops,
                p.received_kbps,
                p.dropped.queue_full,
                p.dropped.late,
                p.dropped.waiting_keyframe,
                p.dropped.decode_errors,
                p.dropped.before_present
            ));
            if let Some(path) = sample.connection.route {
                use campfire_application::media_statistics::MediaRoute;
                let route = match path {
                    MediaRoute::Direct => tr!(iced_share_route_direct),
                    MediaRoute::Unknown => tr!(iced_share_route_unknown),
                };
                let rtt = sample
                    .connection
                    .rtt_ms
                    .map_or_else(|| "—".to_owned(), |rtt| rtt.to_string());
                let loss = sample.connection.outbound_loss_basis_points.map_or_else(
                    || "—".to_owned(),
                    |loss| format!("{:.2}", f64::from(loss) / 100.0),
                );
                result.push('\n');
                result.push_str(&tr!(iced_share_route_sample, route, rtt, loss));
            }
            if let Some(a) = sample.audio {
                let ms =
                    |v: Option<u64>| v.map_or_else(|| "—".to_string(), |value| value.to_string());
                result.push('\n');
                result.push_str(&tr!(
                    iced_share_audio_playout,
                    a.underruns,
                    a.concealed_packets,
                    a.current_gap_ms,
                    ms(a.last_recovery_ms),
                    ms(a.longest_recovery_ms),
                    a.input_drops,
                    a.late_or_repeated_packets
                ));
            }
            result
        },
        error: |error| match error {
            Error::Catalog => tr!(iced_share_error_catalog),
            Error::GraphicsAdapters => tr!(iced_share_graphics_failed),
            Error::Preview => tr!(iced_share_error_preview),
            Error::Timeout => tr!(iced_share_error_timeout),
            Error::Capture => tr!(iced_share_error_capture),
            Error::PermissionDenied => tr!(iced_share_permission_denied),
            Error::Encoder => tr!(iced_share_encoder_failed),
            Error::CodecCompatibility => tr!(iced_share_codec_incompatible),
            Error::Audio => tr!(iced_share_error_audio),
            Error::AudioPlayback => tr!(iced_share_audio_playback_failed),
            Error::NotConnected => tr!(iced_share_error_room),
            Error::Queue(_) => tr!(iced_share_error_queue),
            Error::Save => tr!(could_not_save_settings),
        },
    }
}

fn call_copy() -> crate::CallCopy {
    use crate::localization::tr;
    use campfire_application::calls::{CallPhase, EndReason, Error, MissedReason};

    crate::CallCopy {
        participant_voice: crate::ParticipantVoiceCopy {
            gain: tr!(voice_volume),
            speaking: tr!(iced_peer_speaking),
            muted: tr!(microphone_muted),
            deafened: tr!(iced_peer_deafened),
            failure: tr!(could_not_save_settings),
        },
        title: tr!(call),
        incoming: tr!(incoming_call),
        private_call: tr!(private_call),
        accept: tr!(accept),
        decline: tr!(decline),
        preparing: tr!(the_call_room_is_still_connecting),
        fullscreen: tr!(full_screen),
        exit_fullscreen: tr!(exit_full_screen),
        no_streams: tr!(no_active_streams),
        streams_only: tr!(streams_only),
        tile_options: tr!(more),
        pinned: tr!(pinned),
        pin_tile: tr!(pin_tile),
        unpin_tile: tr!(unpin_tile),
        move_earlier: tr!(move_earlier),
        move_later: tr!(move_later),
        reset_tiles: tr!(reset_room_tile_order),
        enlarge_stream: tr!(enlarge_stream),
        show_all: tr!(show_all),
        stream: tr!(stream),
        stream_connecting: tr!(connecting),
        open_stream_window: tr!(open_in_separate_window),
        show_stream_window: tr!(show_stream_window),
        in_stream_window: tr!(in_a_separate_window),
        layout_error: |error| {
            use campfire_application::room::layout::Error;
            match error {
                Error::Queue(_) => tr!(the_send_queue_is_unavailable_you_can_retry),
                Error::RoomUnavailable => tr!(iced_call_room_required),
                Error::TileUnavailable => tr!(selected_members_are_unavailable),
                Error::Persist => tr!(could_not_save_settings),
            }
        },
        cancel_invite: tr!(cancel_invite),
        hide: tr!(hide),
        switch_voice: tr!(accepting_will_end_your_current_voice_session),
        invitation_details: |room, channel| tr!(invites_you_to, room = room, channel = channel),
        choose: tr!(who_to_call),
        selection_hint: tr!(only_selected_people_will_ring_everyone_in_the_room),
        select_all: tr!(select_all),
        clear: tr!(clear_selection),
        in_room: tr!(in_the_room),
        online_friend: tr!(friend_online),
        join_voice: tr!(join_voice_chat),
        ring_selected: |count| tr!(call_selected, count),
        missed: tr!(missed_calls),
        no_missed: tr!(no_missed_calls_yet),
        missed_contact: tr!(friends_list),
        missed_room: tr!(room_2),
        missed_datetime_format: tr!(missed_call_datetime_format),
        member: tr!(member),
        missed_reason: |reason| match reason {
            MissedReason::Expired => tr!(timed_out),
            MissedReason::CallerEnded => tr!(the_caller_hung_up),
            MissedReason::Disconnected => tr!(connection_interrupted),
        },
        phase: |phase| match phase {
            CallPhase::Preparing => tr!(the_call_room_is_still_connecting),
            CallPhase::Ringing => tr!(calling),
            CallPhase::Accepted => tr!(accepted),
            CallPhase::Declined => tr!(declined),
            CallPhase::Busy => tr!(busy),
            CallPhase::Expired => tr!(invite_expired),
            CallPhase::Cancelled => tr!(iced_call_cancelled),
            CallPhase::Unreachable => tr!(unavailable),
        },
        error: |error| match error {
            Error::Queue(_) => tr!(the_send_queue_is_unavailable_you_can_retry),
            Error::Busy => tr!(busy),
            Error::RoomUnavailable => tr!(iced_call_room_required),
            Error::ContactUnavailable => tr!(friend_is_unavailable_for_a_call),
            Error::NoRecipients => tr!(there_is_no_one_to_call_members_are_already),
            Error::Connection => tr!(iced_call_connection_failed),
        },
        ended: |reason| match reason {
            EndReason::Cancelled => tr!(iced_call_cancelled),
            EndReason::Declined => tr!(declined),
            EndReason::TimedOut => tr!(invite_expired),
            EndReason::Unavailable => tr!(iced_call_connection_failed),
            EndReason::Alone => tr!(private_call_ended_because_everyone_else_left),
        },
    }
}

fn interface_settings_copy() -> crate::InterfaceCopy {
    use crate::localization::tr;

    crate::InterfaceCopy {
        title: tr!(appearance),
        theme: tr!(dark_theme),
        themes: [tr!(classic), tr!(black), tr!(slate), tr!(new_year)],
        accent: tr!(accent_color),
        accents: [tr!(campfire), tr!(blue), tr!(purple), tr!(mint), tr!(pink)],
        scale: tr!(scale),
        scale_hint: tr!(message_100_follows_the_system_display_scale),
        density: tr!(message_density),
        densities: [tr!(comfortable), tr!(compact)],
        reduced_motion: tr!(interface_reduced_motion),
        close_to_tray: tr!(minimize_to_tray),
        close_to_tray_hint: tr!(closing_the_window_keeps_your_call_connected),
        density_hint: tr!(compact_mode_hides_avatars_and_reduces_spacing),
        save_failed: tr!(could_not_save_settings),
    }
}

fn voice_settings_copy() -> crate::VoiceSettingsCopy {
    use crate::localization::tr;

    crate::VoiceSettingsCopy {
        title: tr!(voice),
        input: tr!(microphone),
        output: tr!(headphones_or_speakers),
        default_device: tr!(default),
        unavailable_device: tr!(voice_saved_device_unavailable),
        refresh: tr!(refresh_devices),
        scanning: tr!(voice_device_scanning),
        scan_failed: tr!(voice_device_scan_failed),
        gain: tr!(gain),
        echo: tr!(echo_cancellation),
        noise: tr!(noise_suppression),
        noise_algorithm: tr!(voice_noise_algorithm),
        noise_strength: tr!(voice_noise_strength),
        noise_hint: tr!(voice_noise_strength_hint),
        automatic_gain: tr!(automatic_gain),
        activation: tr!(voice_level_activation),
        threshold: tr!(threshold_dbfs),
        release: |milliseconds| tr!(release_delay, milliseconds = milliseconds),
        save: tr!(save),
        saving: tr!(waiting_to_be_saved),
        saved: tr!(profile_settings_saved),
        save_failed: tr!(could_not_save_settings),
        input_failed: tr!(voice_input_change_failed),
        output_failed: tr!(voice_output_change_failed),
        monitor_label: tr!(local_monitoring),
        level: tr!(microphone_level),
        limiting: tr!(the_limiter_is_reducing_microphone_peaks),
        connecting: tr!(connecting_device),
        check: tr!(test),
        check_hint: tr!(you_will_hear_yourself_through_your_headphones_the_test),
        stop: tr!(stop),
        check_finished: tr!(microphone_test_finished),
        check_failed: tr!(iced_microphone_test_failed),
        check_busy: tr!(leave_the_voice_channel_first),
        push_to_talk: tr!(push_to_talk),
        talk_key: tr!(key),
        special_keys: [
            tr!(space),
            tr!(right_ctrl),
            tr!(right_alt),
            tr!(mouse_button_4),
            tr!(mouse_button_5),
        ],
    }
}

fn storage_settings_copy() -> crate::StorageCopy {
    use crate::localization::tr;
    use campfire_application::storage::Error;

    crate::StorageCopy {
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

fn chat_actions_copy() -> crate::ChatActionsCopy {
    use crate::localization::tr;
    use campfire_application::chat::room_actions::ChatActionError;

    crate::ChatActionsCopy {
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
        unpin_for_room: tr!(unpin_for_room),
        no_shared_pins: tr!(no_shared_pins_yet),
        shared_hint: tr!(the_room_owner_manages_shared_pins_original_messages_come),
        media_caption,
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

fn contacts_copy() -> crate::ContactsCopy {
    use crate::localization::tr;
    use campfire_application::contacts::Error;
    crate::ContactsCopy {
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

fn reactions_copy() -> crate::ReactionCopy {
    use crate::localization::tr;
    use campfire_application::chat::room_reactions::ReactionError;
    crate::ReactionCopy {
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

fn room_files_copy() -> crate::RoomFilesCopy {
    use crate::localization::tr;
    use campfire_application::chat::room_files::FileError;
    crate::RoomFilesCopy {
        filter: |filter| match filter {
            campfire_application::chat::room_files::FileFilter::All => tr!(iced_all_attachments),
            campfire_application::chat::room_files::FileFilter::Files => tr!(files),
            campfire_application::chat::room_files::FileFilter::Images => tr!(png_and_jpeg_images),
            campfire_application::chat::room_files::FileFilter::Media => tr!(stickers_and_emoji),
        },
        jump: tr!(timeline_jump),
        upload: tr!(iced_file_upload),
        complete: tr!(iced_transfer_complete),
        per_second: |size| tr!(iced_transfer_rate, size = size),
        resumed: |size| tr!(iced_transfer_resumed, size = size),
        attach: tr!(attach_a_file),
        title: tr!(send_files),
        room_files: tr!(room_attachments),
        close: tr!(close),
        cancel: tr!(cancel),
        send: tr!(send),
        remove: tr!(remove),
        caption: tr!(add_a_message_to_the_files),
        clipboard_image: tr!(clipboard_image_name),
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
            FileError::Clipboard(error) => match error {
                campfire_application::desktop::ClipboardImageError::Unavailable => {
                    tr!(clipboard_image_unavailable).into()
                }
                campfire_application::desktop::ClipboardImageError::TooLarge => {
                    tr!(clipboard_image_too_large).into()
                }
                campfire_application::desktop::ClipboardImageError::InvalidImage => {
                    tr!(clipboard_image_invalid).into()
                }
            },
            FileError::Prepare => tr!(could_not_prepare_attachment).into(),
            FileError::Download => tr!(iced_file_download_failed).into(),
            FileError::Verify => tr!(iced_file_verify_failed).into(),
            FileError::Reveal => tr!(iced_file_reveal_failed).into(),
        },
    }
}

fn history_search_copy() -> crate::HistorySearchCopy {
    use crate::localization::tr;
    use campfire_application::history::archive::ArchiveReadError;
    crate::HistorySearchCopy {
        room: tr!(search_room_history),
        all_rooms: tr!(search_all_rooms),
        close: tr!(close),
        query: tr!(message_text_or_file_name),
        submit: tr!(search_history),
        filters: tr!(filters),
        author: tr!(author_name_or_id),
        from: tr!(from),
        to: tr!(to),
        date_placeholder: tr!(history_date_placeholder),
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
        archive_error: |error| match error {
            ArchiveReadError::Cancelled => tr!(search_interrupted),
            ArchiveReadError::DirectoryUnavailable | ArchiveReadError::RoomUnavailable => {
                tr!(could_not_read_message_history)
            }
            ArchiveReadError::ArchiveChanged => tr!(iced_history_changed),
            ArchiveReadError::RecordUnreadable | ArchiveReadError::MissingMessage => {
                tr!(original_message_unavailable)
            }
        },
        media_caption,
        results: |total, page| tr!(results_page, total, page),
        skipped: |lines, files| tr!(corrupt_lines_skipped_files_unavailable, lines, files),
    }
}

fn media_caption(text: &str, media: &campfire_application::chat::MediaPreview) -> Option<String> {
    crate::localization::chat_media_caption(text, media.kind, &media.name)
}

fn room_workspace_error(error: &campfire_application::room::RoomError) -> String {
    use crate::localization::tr;
    use campfire_application::room::RoomError;
    match error {
        RoomError::Queue(_) => tr!(the_send_queue_is_unavailable_you_can_retry).into(),
        RoomError::InvalidTitle => tr!(enter_a_room_name).into(),
        RoomError::InvalidInvitation(failure) => super::room_notice::admission(*failure).into(),
        RoomError::PrivateInvitation => tr!(iced_private_invitation).into(),
        RoomError::MissingSavedRoom => tr!(iced_saved_room_missing).into(),
        RoomError::NotConnected => tr!(join_a_room_first).into(),
        RoomError::EmptyMessage => tr!(message).into(),
        RoomError::MessageTooLong => tr!(message_too_long_shorten_it_or_send_it_as).into(),
        RoomError::InvalidMedia => tr!(could_not_open_image).into(),
        RoomError::ReplyUnavailable => tr!(could_not_select_the_original_message).into(),
        RoomError::AccessRevoked => tr!(the_room_owner_revoked_access_for_this_key).into(),
        RoomError::ConnectionFailed(cause) => super::room_notice::connection(
            campfire_application::room::notice::Operation::Room,
            cause,
        ),
        RoomError::Disconnected => tr!(room_disconnected).into(),
        RoomError::Voice(error) => {
            use campfire_application::room::VoiceError;
            match error {
                VoiceError::InputDevice => tr!(voice_input_change_failed),
                VoiceError::OutputDevice => tr!(voice_output_change_failed),
                VoiceError::OutputDisconnected => tr!(audio_output_is_disconnected),
                VoiceError::Stream => tr!(iced_voice_stream_failed),
            }
            .into()
        }
    }
}
