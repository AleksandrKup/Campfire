//! Registers chat compatibility cases in the permanent desktop test executable.

macro_rules! cases {
    ($support:path; $($case:ident),+ $(,)?) => {
        use $support as support;
        $(
            #[test]
            fn $case() {
                support::$case();
            }
        )+
    };
}

mod attachments {
    mod tests {
        cases!(campfire_session::chat::test_support::attachments;
            caption_edits_keep_all_files_and_deletion_removes_the_whole_group,
            grouped_metadata_rejects_duplicates_excess_and_invalid_digests,
        );

        #[test]
        fn legacy_single_files_and_grouped_history_keep_all_metadata() {
            support::legacy_single_files_and_grouped_history_keep_all_metadata(
                &crate::storage::initialize().unwrap().settings,
            );
        }
    }
}

mod channels {
    mod tests {
        cases!(campfire_session::chat::test_support::channels;
            legacy_history_defaults_to_general_and_unknown_channels_are_rejected,
            reading_one_channel_does_not_clear_another_channels_unread_boundary,
            a_revision_cannot_move_an_existing_message_to_another_channel,
            channel_scopes_preserve_general_history_and_isolate_other_drafts,
        );
    }
}

mod mentions {
    mod tests {
        cases!(campfire_session::chat::test_support::mentions;
            exact_identity_is_required_and_code_or_escaped_tokens_do_not_notify,
            unicode_selection_and_byte_limit_do_not_corrupt_drafts,
            display_uses_identity_lookup_and_preserves_code_examples,
        );
    }
}

mod pins {
    mod tests {
        cases!(campfire_session::chat::test_support::pins;
            pins_are_idempotent_and_scoped_to_room_and_author,
            pins_roundtrip_without_copying_message_contents,
            a_pin_tracks_edits_and_does_not_restore_deleted_or_expired_contents,
            reaching_the_limit_does_not_discard_existing_pins_or_prevent_removal,
        );
    }
}

mod revisions {
    mod tests {
        cases!(campfire_session::chat::test_support::revisions;
            edits_are_author_scoped_ordered_and_do_not_rewrite_the_original_send_time,
            deletion_wins_over_out_of_order_edits_and_old_replay_snapshots,
            simultaneous_revisions_converge_and_invalid_or_exhausted_versions_are_rejected,
        );
    }
}

mod reactions {
    cases!(campfire_session::chat::reactions::test_support;
        duplicate_delivery_and_removal_never_increment_or_remove_another_actor,
        invalid_keys_and_unknown_payload_fields_are_rejected,
        out_of_order_text_applies_only_latest_actor_state_and_expires_missing_targets,
    );

    #[test]
    #[cfg(windows)]
    fn locked_journal_rolls_back_and_an_identical_removal_retry_survives_reload() {
        support::locked_journal_rolls_back_and_an_identical_removal_retry_survives_reload(
            &crate::storage::initialize().unwrap().chats,
        )
    }
}
