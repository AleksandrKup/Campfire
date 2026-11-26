//! Registers persisted-history cases in the permanent desktop test executable.

macro_rules! room_history_cases {
    ($($case:ident),+ $(,)?) => {
        $(
            #[test]
            fn $case() {
                campfire_infrastructure::history::rooms::test_support::$case(
                    &crate::storage::test_fixture_root(),
                );
            }
        )+
    };
}

mod archive {
    mod tests {
        room_history_cases!(
            searches_all_files_with_stable_pagination_context_and_bounded_corrupt_records,
        );
    }
}

mod message_changes {
    mod tests {
        room_history_cases!(
            grouped_caption_edits_and_deletion_survive_a_history_rewrite,
            an_incoming_deletion_retries_rewrite_or_append_conflicts_without_changing_its_version,
            permanent_save_errors_do_not_retry_and_a_busy_wait_can_be_cancelled,
            edits_preserve_other_authors_receipts_unknown_fields_and_concurrent_appends,
            another_rewrite_and_cancellation_cannot_commit_a_stale_edit,
            future_revision_records_survive_edit_attempts_and_retention_cleanup,
        );
        #[cfg(windows)]
        room_history_cases!(a_busy_append_tail_and_failed_replace_keep_the_previous_history);
    }
}

mod pending {
    mod tests {
        room_history_cases!(unwritten_history_rows_reload_and_survive_ordered_retry,);
    }
}

mod reactions {
    mod tests {
        room_history_cases!(
            reload_preserves_actor_sets_removals_and_author_scoped_message_ids,
            unknown_schema_is_read_only_and_corrupt_tail_does_not_swallow_new_events,
            retention_preserves_new_events_unknown_records_and_cancellation,
            invalid_room_does_not_create_a_reaction_directory,
        );
    }
}

mod retention {
    mod tests {
        room_history_cases!(
            cleanup_keeps_the_open_room_archive_until_it_is_available,
            retention_uses_local_receipt_time_and_preserves_legacy_corrupt_and_oversized_records,
            concurrent_append_is_preserved_when_the_scanned_file_is_replaced,
            a_large_append_tail_or_another_replacement_prevents_a_stale_commit,
            unknown_receipt_metadata_keeps_a_message_visible_and_ineligible_for_automatic_deletion,
            cancelled_cleanup_and_off_policy_leave_files_unchanged_and_new_appends_survive_partial_lines,
            a_background_job_updates_only_room_journals_and_never_removes_attachments,
            cancellation_after_the_final_tail_sync_preserves_the_original_journal,
            corrupt_or_newer_policy_does_not_recover_a_destructive_backup_or_modify_configuration,
        );
        #[cfg(windows)]
        room_history_cases!(
            a_blocked_atomic_replacement_preserves_the_original_and_removes_its_temporary_copy
        );
    }
}

mod timeline {
    mod checkpoint {
        mod tests {
            room_history_cases!(
                persisted_history_checkpoint_reads_only_appended_tail_and_refreshes_after_rewrite
            );
        }
    }
}

mod direct_messages {
    mod tests {
        #[test]
        fn receipts_survive_reload_and_incoming_and_outgoing_ids_are_independent()
        -> anyhow::Result<()> {
            campfire_infrastructure::history::receipts_survive_reload_and_incoming_and_outgoing_ids_are_independent(
                &crate::storage::initialize()?.settings,
            )
        }
    }
}
