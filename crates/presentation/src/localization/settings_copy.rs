use crate::localization::tr;
use crate::{AvatarCopy, BackupCopy, NetworkCopy, NotificationCopy, RetentionCopy};
use campfire_application::{
    history::retention::Error, network_settings::binding::AdapterFailure, notifications::Kind,
};

pub(super) fn avatar() -> AvatarCopy {
    AvatarCopy {
        title: tr!(avatar),
        choose: tr!(choose_image),
        remove: tr!(remove_avatar),
        open_picker_failed: tr!(could_not_open_the_image_picker),
        read_image_failed: tr!(iced_avatar_invalid_image),
        interrupted: tr!(could_not_finish_picking_an_image),
        save_failed: tr!(could_not_save_avatar),
        backup_warning: tr!(avatar_saved_the_settings_backup_is_unavailable),
    }
}

pub(super) fn backup() -> BackupCopy {
    BackupCopy {
        title: tr!(profile_backup),
        export_description: tr!(backups_save_settings_and_keys_to_datacampfire_backups_and),
        export_password: tr!(backup_password_2),
        minimum_password: tr!(at_least_12_characters),
        repeat_password: tr!(repeat_password),
        passwords_mismatch: tr!(passwords_do_not_match),
        create: tr!(create_backup),
        encrypting: tr!(encrypting_profile),
        exported: tr!(encrypted_backup_saved),
        reveal: tr!(show_in_folder),
        restore_title: tr!(restore_profile),
        restore_description: tr!(the_backup_restores_settings_friends_rooms_and_keys_existing),
        choose: tr!(choose_an_encrypted_backup),
        restore_password: tr!(backup_password),
        enter_password: tr!(enter_the_backup_password),
        verify: tr!(verify_backup),
        verifying: tr!(verifying_the_password_and_backup_contents),
        unnamed: tr!(unnamed),
        profile: |name| tr!(profile_2, name),
        room_identity: tr!(public_member_key),
        contact_identity: tr!(public_contact_key),
        confirm_description: tr!(the_current_profile_will_be_replaced_the_next_time),
        confirm: tr!(restore_profile_and_close_campfire),
        cancel: tr!(cancel_restore),
        staging: tr!(waiting_to_be_saved),
        export_failed: tr!(iced_backup_export_failed),
        inspect_failed: tr!(iced_backup_inspect_failed),
        stage_failed: tr!(iced_backup_restore_failed),
        file_failed: tr!(iced_backup_file_action_failed),
    }
}

pub(super) fn network() -> NetworkCopy {
    NetworkCopy {
        title: tr!(iced_network_settings),
        description: tr!(rooms_and_friends_use_a_shared_udp_port_for),
        bypass: tr!(bypass_vpn),
        adapter_hint: tr!(select_a_physical_adapter),
        no_adapters: tr!(no_physical_wi_fi_or_ethernet_adapters_found),
        adapter_failure,
        bypass_hint: tr!(direct_quic_uses_the_selected_wi_fi_or_ethernet),
        restart: tr!(restart_campfire_to_apply_this_change),
        active_adapter: |name| tr!(active_adapter, name),
        addresses: tr!(direct_access_from_another_network),
        shared_port_unavailable: tr!(the_shared_udp_port_is_unavailable),
        binding_failure: super::room_notice::binding,
        mapping_pending: tr!(getting_the_public_address_and_udp_port),
        mapping_unavailable: tr!(could_not_open_a_temporary_udp_port),
        mapping_failure: super::upnp::failure,
        private_ip: |address| tr!(private_ip, ip = address),
        private_port: |port| tr!(private_udp_port, port),
        public_ip: |address| tr!(public_ip, ip = address),
        public_port: |port| tr!(public_udp_port, port = port),
        refresh: tr!(refresh),
        save: tr!(save),
        wait: tr!(waiting_to_be_saved),
        failed: tr!(could_not_save_settings),
    }
}

pub(super) fn adapter_failure(failure: &AdapterFailure) -> String {
    match failure {
        AdapterFailure::UnsupportedPlatform => tr!(iced_binding_bypass_unsupported),
        AdapterFailure::SelectionRequired => tr!(iced_binding_select_adapter),
        AdapterFailure::Unavailable(name) => return tr!(iced_network_adapter_unavailable, name),
        AdapterFailure::ReadInterfacesFailed => tr!(iced_network_adapters_failed),
        AdapterFailure::ReadAddressesFailed => tr!(iced_binding_adapter_addresses),
    }
    .into()
}

pub(super) fn notifications() -> NotificationCopy {
    NotificationCopy {
        title: tr!(desktop_notification_settings),
        show_desktop: tr!(show_message_and_call_notifications),
        messages: tr!(new_messages),
        mentions_only: tr!(only_mentions_of_me),
        calls: tr!(incoming_calls),
        show_content: tr!(show_notification_previews),
        privacy: tr!(message_and_call_notification_help),
        friends_online: tr!(notify_when_friends_come_online),
        sounds: tr!(notification_sounds),
        ringtone: tr!(incoming_call_sound),
        activity: tr!(join_and_leave_sounds),
        volume: tr!(volume),
        preview_participant: tr!(play_preview),
        preview_ringtone: tr!(iced_preview_ringtone),
        save: tr!(save),
        saving: tr!(waiting_to_be_saved),
        saved: tr!(profile_settings_saved),
        save_failed: tr!(could_not_save_settings),
        preview_failed: tr!(iced_notification_preview_failed),
        generic: |kind| match kind {
            Kind::Message => tr!(new_message_in_campfire),
            Kind::Mention => tr!(you_were_mentioned_in_campfire),
            Kind::Call => tr!(incoming_call_in_campfire),
            Kind::FriendOnline => tr!(friend_is_now_online),
        },
    }
}

pub(super) fn retention() -> RetentionCopy {
    RetentionCopy {
        title: tr!(local_history_retention),
        description: tr!(this_setting_applies_to_messages_and_reactions_in_every),
        waiting: tr!(reading_saved_history),
        unavailable: tr!(automatic_deletion_is_off_because_the_setting_could_not),
        periods: [
            tr!(keep_forever),
            tr!(message_7_days),
            tr!(message_30_days),
            tr!(message_90_days),
            tr!(message_1_year),
        ],
        schedule: tr!(checks_at_startup_and_daily_while_campfire_is_running),
        running: tr!(cleaning_up_history_in_the_background),
        clean_now: tr!(clean_up_now),
        confirm_enable: tr!(enable_and_clean_up_history),
        cancel: tr!(cancel),
        retry: tr!(iced_retention_retry),
        confirmation: |period| tr!(iced_retention_confirm, period),
        finished: |summary| {
            let result = tr!(
                iced_retention_summary,
                summary.removed_messages,
                summary.updated_files,
                summary.preserved_unknown_lines,
                summary.failed_files
            );
            if summary.cancelled {
                tr!(cleanup_stopped, message = result)
            } else {
                result
            }
        },
        error: |error| match error {
            Error::Queue(_) | Error::Busy => tr!(iced_file_busy),
            Error::SavePolicy => tr!(could_not_save_settings),
            Error::Disabled => tr!(iced_retention_disabled),
            Error::Cleanup => tr!(iced_retention_failed),
        },
    }
}
