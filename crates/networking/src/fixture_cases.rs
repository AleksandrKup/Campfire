#![doc(hidden)]
pub mod binding {
    #[cfg(all(feature = "test-support", windows))]
    pub async fn selected_physical_adapter_carries_direct_quic() -> anyhow::Result<()> {
        crate::binding::selected_physical_adapter_carries_direct_quic().await
    }
    pub mod tests {
        pub async fn both_profile_services_accept_the_saved_address_after_rebinding_the_same_key()
        -> anyhow::Result<()> {
            crate::binding::tests::both_profile_services_accept_the_saved_address_after_rebinding_the_same_key().await
        }
        pub async fn occupied_ports_and_unreadable_or_future_configuration_never_silently_change_address()
        -> anyhow::Result<()> {
            crate::binding::tests::occupied_ports_and_unreadable_or_future_configuration_never_silently_change_address().await
        }
    }
}
pub mod connection_status {
    pub mod loss {
        pub mod tests {
            pub fn traffic_window_expires_old_loss_and_idle_is_not_zero_percent() {
                crate::connection_status::loss::tests::traffic_window_expires_old_loss_and_idle_is_not_zero_percent()
            }
            pub fn sparse_traffic_counter_resets_and_delayed_loss_never_produce_invalid_rates() {
                crate::connection_status::loss::tests::sparse_traffic_counter_resets_and_delayed_loss_never_produce_invalid_rates()
            }
        }
    }
    pub mod tests {
        pub async fn real_loopback_traffic_populates_transport_statistics() -> anyhow::Result<()> {
            crate::connection_status::tests::real_loopback_traffic_populates_transport_statistics()
                .await
        }
        pub fn replacing_connection_or_selected_path_discards_old_loss_samples() {
            crate::connection_status::tests::replacing_connection_or_selected_path_discards_old_loss_samples()
        }
    }
}
pub mod contacts {
    pub mod direct_messages {
        pub mod tests {
            pub async fn direct_delivery_requires_the_matching_receipt_and_a_durable_confirmation()
            -> anyhow::Result<()> {
                crate::contacts::direct_messages::tests::direct_delivery_requires_the_matching_receipt_and_a_durable_confirmation().await
            }
            pub fn offline_direct_text_stays_pending_and_confirms_on_retry_with_the_same_id()
            -> anyhow::Result<()> {
                crate::contacts::direct_messages::tests::offline_direct_text_stays_pending_and_confirms_on_retry_with_the_same_id()
            }
            pub fn only_the_friend_can_send_and_duplicate_wire_messages_keep_one_record()
            -> anyhow::Result<()> {
                crate::contacts::direct_messages::tests::only_the_friend_can_send_and_duplicate_wire_messages_keep_one_record()
            }
        }
    }
    pub mod local_network_tests {
        pub fn direct_contact_service_authenticates_presence_and_calls_without_external_services()
        -> anyhow::Result<()> {
            crate::contacts::local_network_tests::direct_contact_service_authenticates_presence_and_calls_without_external_services()
        }
        pub fn saved_friend_address_authenticates_after_contact_service_restart()
        -> anyhow::Result<()> {
            crate::contacts::local_network_tests::saved_friend_address_authenticates_after_contact_service_restart()
        }
    }
    pub mod presence {
        pub mod tests {
            pub fn a_delayed_incoming_ping_cannot_restore_online_after_a_confirmed_invisible_status()
             {
                crate::contacts::presence::tests::a_delayed_incoming_ping_cannot_restore_online_after_a_confirmed_invisible_status()
            }
        }
    }
    pub mod protocol {
        pub mod mutation_tests {
            pub async fn contact_frame_mutations_keep_json_and_size_boundaries() {
                crate::contacts::protocol::mutation_tests::contact_frame_mutations_keep_json_and_size_boundaries().await
            }
            pub async fn extended_contact_parser_mutation_campaign() {
                crate::contacts::protocol::mutation_tests::extended_contact_parser_mutation_campaign().await
            }
        }
    }
    pub mod tests {
        pub fn shared_udp_port_keeps_contacts_available_before_during_and_after_a_room()
        -> anyhow::Result<()> {
            crate::contacts::tests::shared_udp_port_keeps_contacts_available_before_during_and_after_a_room()
        }
        pub fn call_metadata_preserves_legacy_contact_messages() {
            crate::contacts::tests::call_metadata_preserves_legacy_contact_messages()
        }
        pub fn readable_address_name_preserves_contact_wire_format() {
            crate::contacts::tests::readable_address_name_preserves_contact_wire_format()
        }
        pub fn removing_a_friend_revokes_the_saved_token_and_stops_presence_updates() {
            crate::contacts::tests::removing_a_friend_revokes_the_saved_token_and_stops_presence_updates()
        }
        pub fn friends_presence_is_authenticated_and_survives_outside_rooms() {
            crate::contacts::tests::friends_presence_is_authenticated_and_survives_outside_rooms()
        }
    }
}
pub mod errors {
    pub mod tests {
        pub async fn incompatible_version_is_reported_for_room_join_and_friend_call() {
            crate::errors::tests::incompatible_version_is_reported_for_room_join_and_friend_call()
                .await
        }
        pub async fn causes_survive_context_and_remote_reasons_are_not_shown() {
            crate::errors::tests::causes_survive_context_and_remote_reasons_are_not_shown().await
        }
        pub async fn transport_errors_distinguish_refusal_missing_routes_and_self_connection() {
            crate::errors::tests::transport_errors_distinguish_refusal_missing_routes_and_self_connection().await
        }
    }
}
pub mod event_queue {
    pub mod tests {
        pub fn applies_backpressure_and_can_shut_down_with_a_full_queue() {
            crate::event_queue::tests::applies_backpressure_and_can_shut_down_with_a_full_queue()
        }
    }
}
pub mod files {
    pub mod batch {
        pub mod tests {
            pub async fn a_failed_batch_keeps_sources_and_existing_offers_and_removes_new_snapshots()
             {
                crate::files::batch::tests::a_failed_batch_keeps_sources_and_existing_offers_and_removes_new_snapshots().await
            }
        }
    }
    pub mod progress {
        pub mod tests {
            pub fn cancellation_cannot_report_a_committed_file_as_cancelled() {
                crate::files::progress::tests::cancellation_cannot_report_a_committed_file_as_cancelled()
            }
        }
    }
    pub mod published {
        pub mod scope_tests {
            pub async fn restores_only_the_rooms_own_published_attachments() {
                crate::files::published::scope_tests::restores_only_the_rooms_own_published_attachments().await
            }
        }
    }
    pub mod resume_tests {
        pub async fn a_long_outgoing_snapshot_survives_restart_and_keeps_older_downloads_visible() {
            crate::files::resume_tests::a_long_outgoing_snapshot_survives_restart_and_keeps_older_downloads_visible().await
        }
        pub async fn restoring_outgoing_files_skips_an_oversized_descriptor_and_keeps_the_next_offer()
         {
            crate::files::resume_tests::restoring_outgoing_files_skips_an_oversized_descriptor_and_keeps_the_next_offer().await
        }
        pub async fn long_unicode_names_fit_windows_and_previously_valid_names_stay_stable() {
            crate::files::resume_tests::long_unicode_names_fit_windows_and_previously_valid_names_stay_stable().await
        }
        pub async fn interrupted_transfer_resumes_a_saved_prefix_and_excludes_it_from_transfer_speed()
         {
            crate::files::resume_tests::interrupted_transfer_resumes_a_saved_prefix_and_excludes_it_from_transfer_speed().await
        }
        pub async fn zero_offset_starts_a_new_file_and_missing_offset_preserves_a_saved_prefix() {
            crate::files::resume_tests::zero_offset_starts_a_new_file_and_missing_offset_preserves_a_saved_prefix().await
        }
        pub async fn receiving_a_long_unicode_filename_publishes_and_keeps_an_existing_copy() {
            crate::files::resume_tests::receiving_a_long_unicode_filename_publishes_and_keeps_an_existing_copy().await
        }
        pub async fn corrupt_prefix_is_discarded_and_invalid_offsets_preserve_the_existing_partial()
        {
            crate::files::resume_tests::corrupt_prefix_is_discarded_and_invalid_offsets_preserve_the_existing_partial().await
        }
        pub async fn concurrent_downloads_and_final_file_races_never_overwrite_completed_data() {
            crate::files::resume_tests::concurrent_downloads_and_final_file_races_never_overwrite_completed_data().await
        }
        pub async fn explicit_cancellation_discards_a_preexisting_prefix_and_does_not_create_a_final_file()
         {
            crate::files::resume_tests::explicit_cancellation_discards_a_preexisting_prefix_and_does_not_create_a_final_file().await
        }
        pub async fn real_quic_sender_resumes_an_interruption_and_accepts_an_explicit_zero_offset()
        -> anyhow::Result<()> {
            crate::files::resume_tests::real_quic_sender_resumes_an_interruption_and_accepts_an_explicit_zero_offset().await
        }
        pub async fn cancelling_one_upload_does_not_interrupt_another_recipient()
        -> anyhow::Result<()> {
            crate::files::resume_tests::cancelling_one_upload_does_not_interrupt_another_recipient()
                .await
        }
    }
    pub mod tests {
        pub fn local_outgoing_preview_lookup_keeps_received_and_outgoing_separate_and_rejects_traversal()
         {
            crate::files::tests::local_outgoing_preview_lookup_keeps_received_and_outgoing_separate_and_rejects_traversal()
        }
        pub async fn offline_integrity_check_detects_same_size_corruption_without_changing_files() {
            crate::files::tests::offline_integrity_check_detects_same_size_corruption_without_changing_files().await
        }
        pub async fn cancellation_waits_for_in_flight_file_creation_before_cleanup() {
            crate::files::tests::cancellation_waits_for_in_flight_file_creation_before_cleanup()
                .await
        }
        pub async fn cancellation_interrupts_a_stalled_partial_file_and_removes_it() {
            crate::files::tests::cancellation_interrupts_a_stalled_partial_file_and_removes_it()
                .await
        }
        pub async fn verified_download_reports_actual_bytes_and_keeps_an_existing_copy() {
            crate::files::tests::verified_download_reports_actual_bytes_and_keeps_an_existing_copy()
                .await
        }
        pub async fn corrupt_payload_never_becomes_a_downloaded_file() {
            crate::files::tests::corrupt_payload_never_becomes_a_downloaded_file().await
        }
        pub fn downloaded_attachment_is_found_after_restart() {
            crate::files::tests::downloaded_attachment_is_found_after_restart()
        }
        pub async fn failed_snapshot_leaves_no_attachment_directory() {
            crate::files::tests::failed_snapshot_leaves_no_attachment_directory().await
        }
        pub fn hostile_names_stay_in_download_directory() {
            crate::files::tests::hostile_names_stay_in_download_directory()
        }
    }
    pub mod transfer {
        pub mod request_tests {
            pub fn cancelled_partial_open_keeps_the_cancelled_progress_state() {
                crate::files::transfer::request_tests::cancelled_partial_open_keeps_the_cancelled_progress_state()
            }
            pub async fn only_exact_eight_byte_offsets_are_accepted() {
                crate::files::transfer::request_tests::only_exact_eight_byte_offsets_are_accepted()
                    .await
            }
        }
    }
}
pub mod framing {
    pub mod tests {
        pub async fn oversized_prefix_is_rejected_before_reading_an_absent_body() {
            crate::framing::tests::oversized_prefix_is_rejected_before_reading_an_absent_body()
                .await
        }
    }
}
pub mod load_profile {
    pub fn profile_eleven_peer_mesh() -> anyhow::Result<()> {
        crate::load_profile::profile_eleven_peer_mesh()
    }
    pub fn profile_twenty_peer_mesh() -> anyhow::Result<()> {
        crate::load_profile::profile_twenty_peer_mesh()
    }
    pub fn profile_fifty_peer_mesh() -> anyhow::Result<()> {
        crate::load_profile::profile_fifty_peer_mesh()
    }
    pub fn retaining_only_metric_counters_keeps_closed_endpoint_totals_and_exports_no_identity() {
        crate::load_profile::retaining_only_metric_counters_keeps_closed_endpoint_totals_and_exports_no_identity()
    }
}
pub mod mode {
    pub mod tests {
        pub async fn direct_mode_has_no_external_lookup_or_relay_and_can_connect_by_ip()
        -> anyhow::Result<()> {
            crate::mode::tests::direct_mode_has_no_external_lookup_or_relay_and_can_connect_by_ip()
                .await
        }
    }
}
pub mod network_resume {
    #[cfg(windows)]
    pub fn repeated_resume_subscriptions_release_native_handles() -> anyhow::Result<()> {
        crate::network_resume::repeated_resume_subscriptions_release_native_handles()
    }
    pub mod tests {
        pub fn resume_coalesces_notifications_and_retries_only_the_full_service_queue()
        -> anyhow::Result<()> {
            crate::network_resume::tests::resume_coalesces_notifications_and_retries_only_the_full_service_queue()
        }
    }
}
pub mod process_resources {
    pub fn current_process_sampling_preserves_the_transport_report_contract() {
        crate::process_resources::current_process_sampling_preserves_the_transport_report_contract()
    }
    pub fn current_process_thread_sampling_returns_a_live_count() {
        crate::process_resources::current_process_thread_sampling_returns_a_live_count()
    }
    pub mod handle_types {
        #[cfg(windows)]
        pub fn process_handle_categories_detect_owned_events_without_exporting_identifiers()
        -> anyhow::Result<()> {
            crate::process_resources::handle_types::process_handle_categories_detect_owned_events_without_exporting_identifiers()
        }
        #[cfg(windows)]
        pub fn repeated_snapshots_release_their_kernel_handles() -> anyhow::Result<()> {
            crate::process_resources::handle_types::repeated_snapshots_release_their_kernel_handles(
            )
        }
    }
}
pub mod reconnect_fixture {
    pub mod tests {
        pub fn incoming_attempts_keep_unresolved_identity_private_and_redact_addresses() {
            crate::reconnect_fixture::tests::incoming_attempts_keep_unresolved_identity_private_and_redact_addresses()
        }
        pub fn incoming_control_rejects_old_other_host_and_unrelated_failure_events() {
            crate::reconnect_fixture::tests::incoming_control_rejects_old_other_host_and_unrelated_failure_events()
        }
        pub fn native_room_trace_observes_incoming_success_and_alpn_failure() -> anyhow::Result<()>
        {
            crate::reconnect_fixture::tests::native_room_trace_observes_incoming_success_and_alpn_failure()
        }
        pub fn simultaneous_dial_lifecycles_are_retained_below_the_event_limit() {
            crate::reconnect_fixture::tests::simultaneous_dial_lifecycles_are_retained_below_the_event_limit()
        }
        pub fn a_full_reconnect_report_stays_bounded_and_counts_omitted_events() {
            crate::reconnect_fixture::tests::a_full_reconnect_report_stays_bounded_and_counts_omitted_events()
        }
    }
}
pub mod room {
    pub mod access {
        pub mod tests {
            pub fn revocation_restore_and_generations_survive_reload_and_reject_older_decisions() {
                crate::room::access::tests::revocation_restore_and_generations_survive_reload_and_reject_older_decisions()
            }
            pub fn access_decisions_bind_authority_room_member_state_generation_and_name() {
                crate::room::access::tests::access_decisions_bind_authority_room_member_state_generation_and_name()
            }
            pub fn corrupted_or_future_access_files_are_never_replaced_and_close_proofs_are_small()
            {
                crate::room::access::tests::corrupted_or_future_access_files_are_never_replaced_and_close_proofs_are_small()
            }
            pub fn real_quic_revocation_disconnects_the_key_rejects_its_old_permit_and_allows_a_newer_restoration()
             {
                crate::room::access::tests::real_quic_revocation_disconnects_the_key_rejects_its_old_permit_and_allows_a_newer_restoration()
            }
            pub fn a_handshake_batch_never_persists_a_partial_or_conflicting_policy() {
                crate::room::access::tests::a_handshake_batch_never_persists_a_partial_or_conflicting_policy()
            }
            pub fn profile_access_restore_keeps_newer_local_decisions_and_rejects_modified_records()
            {
                crate::room::access::tests::profile_access_restore_keeps_newer_local_decisions_and_rejects_modified_records()
            }
            pub fn startup_can_learn_a_newer_restoration_but_an_active_room_does_not_wait_on_revocation()
             {
                crate::room::access::tests::startup_can_learn_a_newer_restoration_but_an_active_room_does_not_wait_on_revocation()
            }
            pub fn an_unavailable_backup_path_cannot_split_live_and_persisted_access_policy() {
                crate::room::access::tests::an_unavailable_backup_path_cannot_split_live_and_persisted_access_policy()
            }
            #[cfg(windows)]
            pub fn a_failed_authoritative_file_replacement_keeps_access_memory_and_disk_unchanged()
            {
                crate::room::access::tests::a_failed_authoritative_file_replacement_keeps_access_memory_and_disk_unchanged()
            }
        }
    }
    pub mod admission {
        pub mod delegation_tests {
            pub fn delegated_permit_binds_issuer_certificate_target_and_expiry_while_legacy_permits_still_work()
             {
                crate::room::admission::delegation_tests::delegated_permit_binds_issuer_certificate_target_and_expiry_while_legacy_permits_still_work()
            }
            pub fn revoking_an_organizer_invalidates_delegated_permits_without_marking_the_guest_revoked()
             {
                crate::room::admission::delegation_tests::revoking_an_organizer_invalidates_delegated_permits_without_marking_the_guest_revoked()
            }
            pub async fn revocation_during_pending_approval_cannot_persist_or_issue_a_new_guest_permit()
             {
                crate::room::admission::delegation_tests::revocation_during_pending_approval_cannot_persist_or_issue_a_new_guest_permit().await
            }
            pub fn removing_admission_power_keeps_the_organizer_membership_lease_but_access_revocation_does_not()
             {
                crate::room::admission::delegation_tests::removing_admission_power_keeps_the_organizer_membership_lease_but_access_revocation_does_not()
            }
            pub fn private_calls_cannot_delegate_admission_or_use_a_public_room_delegated_permit() {
                crate::room::admission::delegation_tests::private_calls_cannot_delegate_admission_or_use_a_public_room_delegated_permit()
            }
            pub async fn accepting_a_valid_delegated_permit_does_not_reissue_or_launder_its_authority()
             {
                crate::room::admission::delegation_tests::accepting_a_valid_delegated_permit_does_not_reissue_or_launder_its_authority().await
            }
            pub async fn organizer_approval_requires_confirmation_after_revocation_regrant_and_restart()
             {
                crate::room::admission::delegation_tests::organizer_approval_requires_confirmation_after_revocation_regrant_and_restart().await
            }
            pub async fn renewal_in_the_same_epoch_preserves_saved_approval_after_restart() {
                crate::room::admission::delegation_tests::renewal_in_the_same_epoch_preserves_saved_approval_after_restart().await
            }
            pub fn legacy_approvals_belong_only_to_the_creator_and_unknown_formats_fail_closed() {
                crate::room::admission::delegation_tests::legacy_approvals_belong_only_to_the_creator_and_unknown_formats_fail_closed()
            }
            pub async fn revocation_and_regrant_while_approval_is_pending_requires_a_new_request() {
                crate::room::admission::delegation_tests::revocation_and_regrant_while_approval_is_pending_requires_a_new_request().await
            }
            pub async fn importing_another_organizer_identity_cannot_reuse_local_approvals_from_the_same_epoch()
             {
                crate::room::admission::delegation_tests::importing_another_organizer_identity_cannot_reuse_local_approvals_from_the_same_epoch().await
            }
        }
        pub mod tests {
            pub async fn an_invitation_expiring_while_approval_is_pending_does_not_save_access() {
                crate::room::admission::tests::an_invitation_expiring_while_approval_is_pending_does_not_save_access().await
            }
            pub async fn membership_survives_reissue_but_respects_revocation_and_observer_identity()
            {
                crate::room::admission::tests::membership_survives_reissue_but_respects_revocation_and_observer_identity().await
            }
            pub fn permits_bind_host_room_member_version_signature_and_expiration() {
                crate::room::admission::tests::permits_bind_host_room_member_version_signature_and_expiration()
            }
        }
    }
    pub mod admission_tests {
        pub fn automatic_invitation_waits_for_an_offline_participant_and_admits_without_owner() {
            crate::room::admission_tests::automatic_invitation_waits_for_an_offline_participant_and_admits_without_owner()
        }
        pub fn approval_is_required_for_a_new_key_and_survives_host_and_guest_restart() {
            crate::room::admission_tests::approval_is_required_for_a_new_key_and_survives_host_and_guest_restart()
        }
        pub fn closing_before_approval_releases_the_request_for_the_same_key() {
            crate::room::admission_tests::closing_before_approval_releases_the_request_for_the_same_key()
        }
        pub fn signed_admission_forms_a_mesh_and_cannot_be_bypassed_via_a_neighbor() {
            crate::room::admission_tests::signed_admission_forms_a_mesh_and_cannot_be_bypassed_via_a_neighbor()
        }
    }
    pub mod avatar_tests {
        pub fn room_avatars_are_requested_by_digest_and_follow_the_authenticated_member() {
            crate::room::avatar_tests::room_avatars_are_requested_by_digest_and_follow_the_authenticated_member()
        }
    }
    pub mod connections {
        pub mod tests {
            pub async fn roster_uses_authenticated_observed_tuple_without_accumulating_hints()
            -> anyhow::Result<()> {
                crate::room::connections::tests::roster_uses_authenticated_observed_tuple_without_accumulating_hints().await
            }
        }
        pub mod pending {
            pub mod tests {
                pub async fn stale_completion_cannot_remove_a_replacement_and_acceptance_does_not_abort_setup()
                 {
                    crate::room::connections::pending::tests::stale_completion_cannot_remove_a_replacement_and_acceptance_does_not_abort_setup().await
                }
                pub async fn leaving_the_room_cancels_every_unaccepted_worker() {
                    crate::room::connections::pending::tests::leaving_the_room_cancels_every_unaccepted_worker().await
                }
            }
        }
        pub mod transport {
            pub mod one_way_fixture {
                pub async fn classify_the_handshakes_when_only_the_return_direction_is_lost()
                -> anyhow::Result<()> {
                    crate::room::connections::transport::one_way_fixture::classify_the_handshakes_when_only_the_return_direction_is_lost().await
                }
            }
            pub mod tests {
                pub async fn a_silent_transport_expires_and_a_fresh_attempt_remains_usable()
                -> anyhow::Result<()> {
                    crate::room::connections::transport::tests::a_silent_transport_expires_and_a_fresh_attempt_remains_usable().await
                }
            }
        }
    }
    pub mod delegations {
        pub mod tests {
            pub fn admission_delegation_revocation_survives_restart_and_blocks_old_certificates() {
                crate::room::delegations::tests::admission_delegation_revocation_survives_restart_and_blocks_old_certificates()
            }
            pub fn delegation_binds_every_permission_field_and_rejects_other_signers() {
                crate::room::delegations::tests::delegation_binds_every_permission_field_and_rejects_other_signers()
            }
            pub fn delegation_batches_are_atomic_and_expired_certificates_never_grant_admission() {
                crate::room::delegations::tests::delegation_batches_are_atomic_and_expired_certificates_never_grant_admission()
            }
            pub fn renewing_admission_permissions_keeps_existing_permits_but_revocation_does_not() {
                crate::room::delegations::tests::renewing_admission_permissions_keeps_existing_permits_but_revocation_does_not()
            }
            #[cfg(windows)]
            pub fn permission_commit_cannot_diverge_on_backup_or_authoritative_file_write_errors() {
                crate::room::delegations::tests::permission_commit_cannot_diverge_on_backup_or_authoritative_file_write_errors()
            }
            pub fn real_quic_organizer_admits_a_new_key_after_creator_stops_and_preserves_chat_and_voice()
             {
                crate::room::delegations::tests::real_quic_organizer_admits_a_new_key_after_creator_stops_and_preserves_chat_and_voice()
            }
            pub fn real_quic_revoking_admission_power_invalidates_guest_permit_and_creator_can_reconfirm_it()
             {
                crate::room::delegations::tests::real_quic_revoking_admission_power_invalidates_guest_permit_and_creator_can_reconfirm_it()
            }
            pub fn restoring_older_delegations_cannot_restore_revoked_power_and_tampering_is_atomic()
             {
                crate::room::delegations::tests::restoring_older_delegations_cannot_restore_revoked_power_and_tampering_is_atomic()
            }
            pub fn real_quic_pending_request_closes_when_the_organizer_loses_admission_power() {
                crate::room::delegations::tests::real_quic_pending_request_closes_when_the_organizer_loses_admission_power()
            }
            pub fn real_quic_an_offline_assigned_organizer_learns_its_certificate_without_creator_or_old_permit()
             {
                crate::room::delegations::tests::real_quic_an_offline_assigned_organizer_learns_its_certificate_without_creator_or_old_permit()
            }
        }
    }
    pub mod discovery {
        pub mod tests {
            pub fn reverse_dial_waits_for_the_preferred_direction_without_resetting_on_new_rosters()
            {
                crate::room::discovery::tests::reverse_dial_waits_for_the_preferred_direction_without_resetting_on_new_rosters()
            }
            pub fn a_selected_direct_path_fits_even_when_the_advertised_list_is_full() {
                crate::room::discovery::tests::a_selected_direct_path_fits_even_when_the_advertised_list_is_full()
            }
            pub fn contact_routes_refresh_known_keys_without_enrolling_other_friends() {
                crate::room::discovery::tests::contact_routes_refresh_known_keys_without_enrolling_other_friends()
            }
            pub fn a_network_change_retries_confirmed_routes_without_promoting_untrusted_hints_or_writing_data()
             {
                crate::room::discovery::tests::a_network_change_retries_confirmed_routes_without_promoting_untrusted_hints_or_writing_data()
            }
            pub fn only_authenticated_routes_are_persisted_and_cache_cannot_cross_rooms_or_future_versions()
             {
                crate::room::discovery::tests::only_authenticated_routes_are_persisted_and_cache_cannot_cross_rooms_or_future_versions()
            }
            pub fn retries_use_backoff_and_give_untried_candidates_a_turn_without_dialing_self() {
                crate::room::discovery::tests::retries_use_backoff_and_give_untried_candidates_a_turn_without_dialing_self()
            }
            pub fn fresh_roster_routes_shorten_backoff_without_retrying_an_unchanged_address() {
                crate::room::discovery::tests::fresh_roster_routes_shorten_backoff_without_retrying_an_unchanged_address()
            }
            pub fn fresh_roster_routes_take_precedence_in_a_full_saved_address_list() {
                crate::room::discovery::tests::fresh_roster_routes_take_precedence_in_a_full_saved_address_list()
            }
            pub fn discovery_roster_fits_the_control_frame_with_fifty_active_voice_listeners() {
                crate::room::discovery::tests::discovery_roster_fits_the_control_frame_with_fifty_active_voice_listeners()
            }
            pub fn stale_and_oversized_caches_are_bounded_and_do_not_replace_future_data() {
                crate::room::discovery::tests::stale_and_oversized_caches_are_bounded_and_do_not_replace_future_data()
            }
            pub fn large_confirmed_route_sets_are_saved_within_the_readable_file_budget() {
                crate::room::discovery::tests::large_confirmed_route_sets_are_saved_within_the_readable_file_budget()
            }
        }
    }
    pub mod discovery_tests {
        pub fn rejected_renewals_do_not_announce_a_guest_or_interrupt_other_voice_links()
        -> anyhow::Result<()> {
            crate::room::discovery_tests::rejected_renewals_do_not_announce_a_guest_or_interrupt_other_voice_links()
        }
        pub fn returning_guest_keeps_valid_membership_when_the_creator_clock_is_ahead()
        -> anyhow::Result<()> {
            crate::room::discovery_tests::returning_guest_keeps_valid_membership_when_the_creator_clock_is_ahead()
        }
        pub fn first_join_waits_for_a_valid_grant_then_retries_without_restart()
        -> anyhow::Result<()> {
            crate::room::discovery_tests::first_join_waits_for_a_valid_grant_then_retries_without_restart()
        }
        pub fn a_creator_with_a_new_port_recovers_an_admitted_member_on_their_saved_route() {
            crate::room::discovery_tests::a_creator_with_a_new_port_recovers_an_admitted_member_on_their_saved_route()
        }
        pub fn admitted_peers_recover_after_individual_and_simultaneous_restarts_without_the_creator()
         {
            crate::room::discovery_tests::admitted_peers_recover_after_individual_and_simultaneous_restarts_without_the_creator()
        }
        pub fn orphaned_room_connects_guests_discovered_through_a_common_member() {
            crate::room::discovery_tests::orphaned_room_connects_guests_discovered_through_a_common_member()
        }
        pub fn lower_key_guest_can_dial_the_other_guest_while_both_see_the_creator() {
            crate::room::discovery_tests::lower_key_guest_can_dial_the_other_guest_while_both_see_the_creator()
        }
        pub fn three_clients_recover_after_a_temporary_admission_refusal_without_restart() {
            crate::room::discovery_tests::three_clients_recover_after_a_temporary_admission_refusal_without_restart()
        }
        pub fn three_clients_retry_after_expired_admission_without_restart() {
            crate::room::discovery_tests::three_clients_retry_after_expired_admission_without_restart()
        }
        pub fn a_new_guest_uses_the_creator_address_learned_through_a_common_member() {
            crate::room::discovery_tests::a_new_guest_uses_the_creator_address_learned_through_a_common_member()
        }
        pub fn creator_recovers_a_returning_guest_through_their_common_member() {
            crate::room::discovery_tests::creator_recovers_a_returning_guest_through_their_common_member()
        }
        pub fn two_pairs_recover_after_a_wrong_room_handshake() {
            crate::room::discovery_tests::two_pairs_recover_after_a_wrong_room_handshake()
        }
        pub fn reverse_connection_restores_the_guest_permit() {
            crate::room::discovery_tests::reverse_connection_restores_the_guest_permit()
        }
        pub fn former_members_rejoin_after_a_month_without_the_owner_or_a_fresh_link() {
            crate::room::discovery_tests::former_members_rejoin_after_a_month_without_the_owner_or_a_fresh_link()
        }
        pub fn surviving_mesh_recovers_one_dropped_edge_without_restarting_members() {
            crate::room::discovery_tests::surviving_mesh_recovers_one_dropped_edge_without_restarting_members()
        }
        pub fn resume_notifications_keep_the_live_room_and_voice_route() -> anyhow::Result<()> {
            crate::room::discovery_tests::resume_notifications_keep_the_live_room_and_voice_route()
        }
        pub fn a_resumed_creator_recovers_a_returning_member_without_changing_its_own_address() {
            crate::room::discovery_tests::a_resumed_creator_recovers_a_returning_member_without_changing_its_own_address()
        }
        pub fn restarted_creator_reaches_an_admitted_peer_that_advertised_a_stale_address()
        -> anyhow::Result<()> {
            crate::room::discovery_tests::restarted_creator_reaches_an_admitted_peer_that_advertised_a_stale_address()
        }
        pub fn reverse_recovery_with_and_without_guest_dial() {
            crate::room::discovery_tests::reverse_recovery_with_and_without_guest_dial()
        }
        pub async fn network_change_closes_stalled_handshakes_and_starts_a_fresh_attempt()
        -> anyhow::Result<()> {
            crate::room::discovery_tests::network_change_closes_stalled_handshakes_and_starts_a_fresh_attempt().await
        }
        #[cfg(windows)]
        pub async fn saved_invitation_authenticates_room_using_only_its_public_route()
        -> anyhow::Result<()> {
            crate::room::discovery_tests::saved_invitation_authenticates_room_using_only_its_public_route().await
        }
        pub mod background_failures {
            pub fn an_offline_discovery_peer_does_not_report_room_failure_while_the_creator_is_connected()
             {
                crate::room::discovery_tests::background_failures::an_offline_discovery_peer_does_not_report_room_failure_while_the_creator_is_connected()
            }
        }
        pub mod process_restart {
            #[cfg(windows)]
            pub fn native_process_restart_keeps_identity_and_recovers_chat_files_and_voice()
            -> anyhow::Result<()> {
                crate::room::discovery_tests::process_restart::native_process_restart_keeps_identity_and_recovers_chat_files_and_voice()
            }
            #[cfg(windows)]
            pub fn room_process_child() -> anyhow::Result<()> {
                crate::room::discovery_tests::process_restart::room_process_child()
            }
        }
        pub mod rebind_control {
            pub async fn saved_and_current_routes_after_network_change() -> anyhow::Result<()> {
                crate::room::discovery_tests::rebind_control::saved_and_current_routes_after_network_change().await
            }
            pub async fn fresh_pairs_compare_network_change_after_guest_rebind()
            -> anyhow::Result<()> {
                crate::room::discovery_tests::rebind_control::fresh_pairs_compare_network_change_after_guest_rebind().await
            }
            pub async fn silent_route_distinguishes_outgoing_bytes_from_listener_activity()
            -> anyhow::Result<()> {
                crate::room::discovery_tests::rebind_control::silent_route_distinguishes_outgoing_bytes_from_listener_activity().await
            }
        }
        pub mod return_destinations {
            pub fn obsolete_destination_counts_only_the_bound_guests_datagrams() {
                crate::room::discovery_tests::return_destinations::obsolete_destination_counts_only_the_bound_guests_datagrams()
            }
        }
        pub mod return_transmits {
            pub fn reads_direct_paths_with_and_without_a_requested_source() {
                crate::room::discovery_tests::return_transmits::reads_direct_paths_with_and_without_a_requested_source()
            }
            #[cfg(windows)]
            pub fn windows_udp_send_can_report_success_after_a_socket_error() -> anyhow::Result<()>
            {
                crate::room::discovery_tests::return_transmits::windows_udp_send_can_report_success_after_a_socket_error()
            }
            pub mod send_errors {
                pub fn classifies_the_failed_transmit_independently_of_success_events() {
                    crate::room::discovery_tests::return_transmits::send_errors::classifies_the_failed_transmit_independently_of_success_events()
                }
            }
        }
        pub mod reverse_tuple {
            pub fn listener_handshake_and_post_close_udp() {
                crate::room::discovery_tests::reverse_tuple::listener_handshake_and_post_close_udp()
            }
        }
        pub mod strict_udp {
            #[cfg(windows)]
            pub fn distinguishes_native_rejection_from_delivery_for_both_source_modes()
            -> std::io::Result<()> {
                crate::room::discovery_tests::strict_udp::distinguishes_native_rejection_from_delivery_for_both_source_modes()
            }
            pub fn counts_distinct_returned_segments_and_checks_their_source() -> std::io::Result<()>
            {
                crate::room::discovery_tests::strict_udp::counts_distinct_returned_segments_and_checks_their_source()
            }
            pub fn bounds_replay_without_changing_original_segmentation() {
                crate::room::discovery_tests::strict_udp::bounds_replay_without_changing_original_segmentation()
            }
        }
    }
    pub mod event_bridge {
        pub mod tests {
            pub fn room_messages_are_saved_before_delivery_and_replays_do_not_duplicate_history() {
                crate::room::event_bridge::tests::room_messages_are_saved_before_delivery_and_replays_do_not_duplicate_history()
            }
        }
    }
    pub mod invitation_tests {
        pub fn expiration_blocks_new_keys_renewal_reaches_peers_and_approved_keys_can_return() {
            crate::room::invitation_tests::expiration_blocks_new_keys_renewal_reaches_peers_and_approved_keys_can_return()
        }
    }
    pub mod invitations {
        pub mod tests {
            pub fn invitation_deadline_is_signed_and_renewal_keeps_the_room_identity() {
                crate::room::invitations::tests::invitation_deadline_is_signed_and_renewal_keeps_the_room_identity()
            }
        }
    }
    pub mod load_tests {
        pub mod resource_soak {
            pub fn repeated_sessions_release_transport_resources() -> anyhow::Result<()> {
                crate::room::load_tests::resource_soak::repeated_sessions_release_transport_resources()
            }
        }
    }
    pub mod pins {
        pub mod tests {
            pub fn removal_survives_restart_and_rejects_a_replayed_pin() {
                crate::room::pins::tests::removal_survives_restart_and_rejects_a_replayed_pin()
            }
            pub fn signature_covers_room_author_message_state_generation_and_creator() {
                crate::room::pins::tests::signature_covers_room_author_message_state_generation_and_creator()
            }
            pub fn corrupt_or_newer_pin_files_stop_loading_without_overwriting_data() {
                crate::room::pins::tests::corrupt_or_newer_pin_files_stop_loading_without_overwriting_data()
            }
            pub fn real_quic_shares_pins_with_late_joiners_and_rejects_changes_from_a_guest() {
                crate::room::pins::tests::real_quic_shares_pins_with_late_joiners_and_rejects_changes_from_a_guest()
            }
            pub fn an_invalid_or_conflicting_batch_cannot_persist_its_valid_prefix() {
                crate::room::pins::tests::an_invalid_or_conflicting_batch_cannot_persist_its_valid_prefix()
            }
            #[cfg(windows)]
            pub fn shared_pin_commit_has_one_authoritative_file_and_failed_replacement_keeps_state()
            {
                crate::room::pins::tests::shared_pin_commit_has_one_authoritative_file_and_failed_replacement_keeps_state()
            }
        }
    }
    pub mod private_calls {
        pub mod tests {
            pub fn private_call_members_are_signed_and_do_not_change_shared_room_identifiers() {
                crate::room::private_calls::tests::private_call_members_are_signed_and_do_not_change_shared_room_identifiers()
            }
            pub fn real_quic_private_call_admits_invited_keys_and_rejects_an_outsider_at_both_neighbors()
             {
                crate::room::private_calls::tests::real_quic_private_call_admits_invited_keys_and_rejects_an_outsider_at_both_neighbors()
            }
        }
    }
    pub mod protocol {
        pub mod mutation_tests {
            pub fn invitations_require_direct_routes_for_the_host_and_any_other_entry_point()
            -> anyhow::Result<()> {
                crate::room::protocol::mutation_tests::invitations_require_direct_routes_for_the_host_and_any_other_entry_point()
            }
            pub async fn room_frame_and_signed_invitation_mutations_keep_parser_invariants() {
                crate::room::protocol::mutation_tests::room_frame_and_signed_invitation_mutations_keep_parser_invariants().await
            }
            pub async fn extended_room_parser_mutation_campaign() {
                crate::room::protocol::mutation_tests::extended_room_parser_mutation_campaign()
                    .await
            }
        }
        pub mod prefix_tests {
            pub fn the_stable_prefix_preserves_the_signed_room_and_validates_the_envelope() {
                crate::room::protocol::prefix_tests::the_stable_prefix_preserves_the_signed_room_and_validates_the_envelope()
            }
        }
    }
    pub mod recent_messages {
        pub mod tests {
            pub fn replay_uses_the_latest_revision_and_a_deleted_message_never_restores_its_body() {
                crate::room::recent_messages::tests::replay_uses_the_latest_revision_and_a_deleted_message_never_restores_its_body()
            }
            pub fn replay_is_bounded_keeps_ids_and_never_discloses_older_messages_to_a_new_recipient()
             {
                crate::room::recent_messages::tests::replay_is_bounded_keeps_ids_and_never_discloses_older_messages_to_a_new_recipient()
            }
        }
    }
    pub mod runtime {
        pub mod tests {
            pub async fn orphaned_common_member_announces_despite_a_lower_connected_key()
            -> anyhow::Result<()> {
                crate::room::runtime::tests::orphaned_common_member_announces_despite_a_lower_connected_key().await
            }
            pub fn a_full_peer_queue_retries_the_current_contact_and_stops_after_disconnect() {
                crate::room::runtime::tests::a_full_peer_queue_retries_the_current_contact_and_stops_after_disconnect()
            }
            pub fn a_full_peer_queue_retries_the_latest_own_address_without_stale_metadata() {
                crate::room::runtime::tests::a_full_peer_queue_retries_the_latest_own_address_without_stale_metadata()
            }
            pub async fn cancelled_candidate_preserves_live_link_and_old_events_are_rejected()
            -> anyhow::Result<()> {
                crate::room::runtime::tests::cancelled_candidate_preserves_live_link_and_old_events_are_rejected().await
            }
            pub fn crossed_dials_choose_the_same_connection_at_both_ends() {
                crate::room::runtime::tests::crossed_dials_choose_the_same_connection_at_both_ends()
            }
        }
    }
    pub mod stream_viewers {
        pub mod tests {
            pub fn hevc_uses_capabilities_of_every_current_viewer() {
                crate::room::stream_viewers::tests::hevc_uses_capabilities_of_every_current_viewer()
            }
            pub fn viewer_lists_follow_each_publisher_and_clear_on_unwatch_disconnect_and_stop() {
                crate::room::stream_viewers::tests::viewer_lists_follow_each_publisher_and_clear_on_unwatch_disconnect_and_stop()
            }
        }
    }
    pub mod tests {
        pub fn real_quic_delivers_one_message_with_all_files_and_downloads_each_snapshot() {
            crate::room::tests::real_quic_delivers_one_message_with_all_files_and_downloads_each_snapshot()
        }
        pub fn chat_pressure_never_blocks_watch_or_voice_route_and_then_drains_in_order() {
            crate::room::tests::chat_pressure_never_blocks_watch_or_voice_route_and_then_drains_in_order()
        }
        pub fn outgoing_media_continues_while_chat_history_write_and_room_events_are_blocked() {
            crate::room::tests::outgoing_media_continues_while_chat_history_write_and_room_events_are_blocked()
        }
        pub fn real_quic_deleting_a_message_stops_new_downloads_without_leaving_the_room() {
            crate::room::tests::real_quic_deleting_a_message_stops_new_downloads_without_leaving_the_room()
        }
        pub fn real_quic_reactions_bind_actor_to_connection_and_remain_idempotent() {
            crate::room::tests::real_quic_reactions_bind_actor_to_connection_and_remain_idempotent()
        }
        pub fn real_quic_text_and_asynchronous_file_preparation_keep_the_selected_channel() {
            crate::room::tests::real_quic_text_and_asynchronous_file_preparation_keep_the_selected_channel()
        }
        pub fn message_changes_bind_the_author_to_the_connection_and_deliver_edits_and_deletion() {
            crate::room::tests::message_changes_bind_the_author_to_the_connection_and_deliver_edits_and_deletion()
        }
        pub fn selected_room_call_rings_only_chosen_peers_and_an_empty_selection_never_broadcasts()
        {
            crate::room::tests::selected_room_call_rings_only_chosen_peers_and_an_empty_selection_never_broadcasts()
        }
        pub fn local_network_room_requires_admission_and_delivers_chat_and_voice_by_ip() {
            crate::room::tests::local_network_room_requires_admission_and_delivers_chat_and_voice_by_ip()
        }
        pub fn live_room_nickname_updates_the_authenticated_member_and_new_messages() {
            crate::room::tests::live_room_nickname_updates_the_authenticated_member_and_new_messages(
            )
        }
        pub fn room_display_names_bound_unicode_and_ignore_control_characters() {
            crate::room::tests::room_display_names_bound_unicode_and_ignore_control_characters()
        }
        pub fn readable_member_address_preserves_room_wire_format() {
            crate::room::tests::readable_member_address_preserves_room_wire_format()
        }
        pub fn sticker_reaches_a_second_peer_without_installing_the_pack() {
            crate::room::tests::sticker_reaches_a_second_peer_without_installing_the_pack()
        }
        pub fn oversized_message_does_not_disconnect_room() {
            crate::room::tests::oversized_message_does_not_disconnect_room()
        }
        pub fn a_reply_keeps_the_original_author_and_message_id_across_local_peers() {
            crate::room::tests::a_reply_keeps_the_original_author_and_message_id_across_local_peers(
            )
        }
        pub async fn discarded_link_does_not_emit_room_events() {
            crate::room::tests::discarded_link_does_not_emit_room_events().await
        }
        pub fn concurrent_guest_with_same_key_uses_one_roster_entry() {
            crate::room::tests::concurrent_guest_with_same_key_uses_one_roster_entry()
        }
        pub fn room_friend_requests_presence_and_ringing() {
            crate::room::tests::room_friend_requests_presence_and_ringing()
        }
        pub fn room_identity_persists_across_rejoins_and_is_independent_of_nickname() {
            crate::room::tests::room_identity_persists_across_rejoins_and_is_independent_of_nickname(
            )
        }
        pub fn eleven_peers_form_mesh_and_exchange_messages() {
            crate::room::tests::eleven_peers_form_mesh_and_exchange_messages()
        }
        pub fn twenty_peers_form_mesh_and_exchange_messages() {
            crate::room::tests::twenty_peers_form_mesh_and_exchange_messages()
        }
        pub fn room_can_shut_down_when_the_command_queue_has_no_capacity() -> anyhow::Result<()> {
            crate::room::tests::room_can_shut_down_when_the_command_queue_has_no_capacity()
        }
        pub fn a_shared_udp_port_does_not_accept_an_invitation_for_a_different_room()
        -> anyhow::Result<()> {
            crate::room::tests::a_shared_udp_port_does_not_accept_an_invitation_for_a_different_room(
            )
        }
        pub fn fifty_peers_form_mesh_and_exchange_messages() {
            crate::room::tests::fifty_peers_form_mesh_and_exchange_messages()
        }
    }
    pub mod voice {
        pub mod tests {
            pub fn presence_retains_its_legacy_voice_fields_and_normalizes_detached_routes() {
                crate::room::voice::tests::presence_retains_its_legacy_voice_fields_and_normalizes_detached_routes()
            }
            pub fn real_quic_keeps_voice_channels_separate_and_moves_a_speaker_without_old_capture_frames()
             {
                crate::room::voice::tests::real_quic_keeps_voice_channels_separate_and_moves_a_speaker_without_old_capture_frames()
            }
            pub fn a_microphone_sender_keeps_its_capture_epoch_after_a_channel_move() {
                crate::room::voice::tests::a_microphone_sender_keeps_its_capture_epoch_after_a_channel_move()
            }
            pub fn a_stalled_voice_sender_keeps_recent_speech_and_discards_expired_frames() {
                crate::room::voice::tests::a_stalled_voice_sender_keeps_recent_speech_and_discards_expired_frames()
            }
            pub fn an_empty_voice_queue_wakes_and_closes_without_losing_the_last_frame() {
                crate::room::voice::tests::an_empty_voice_queue_wakes_and_closes_without_losing_the_last_frame()
            }
            pub fn returning_to_a_channel_discards_its_old_listener_queue_without_blocking_the_gui()
            {
                crate::room::voice::tests::returning_to_a_channel_discards_its_old_listener_queue_without_blocking_the_gui()
            }
            pub fn replacing_or_stopping_a_connection_invalidates_already_received_frames() {
                crate::room::voice::tests::replacing_or_stopping_a_connection_invalidates_already_received_frames()
            }
            pub fn voice_envelopes_reject_legacy_frames_unknown_channels_and_wrong_routes() {
                crate::room::voice::tests::voice_envelopes_reject_legacy_frames_unknown_channels_and_wrong_routes()
            }
            pub fn subscribed_voice_bypasses_an_unpolled_event_queue_and_returns_to_polling_on_drop()
             {
                crate::room::voice::tests::subscribed_voice_bypasses_an_unpolled_event_queue_and_returns_to_polling_on_drop()
            }
            pub fn replacing_a_voice_subscription_survives_the_previous_lease_being_dropped() {
                crate::room::voice::tests::replacing_a_voice_subscription_survives_the_previous_lease_being_dropped()
            }
            pub fn subscribed_playback_rechecks_listener_epochs_and_peer_lifetime() {
                crate::room::voice::tests::subscribed_playback_rechecks_listener_epochs_and_peer_lifetime()
            }
            pub fn leaving_voice_waits_for_an_in_progress_inbox_enqueue_before_playback_is_cleared()
            {
                crate::room::voice::tests::leaving_voice_waits_for_an_in_progress_inbox_enqueue_before_playback_is_cleared()
            }
            pub fn detaching_output_waits_until_its_last_in_progress_delivery_finishes() {
                crate::room::voice::tests::detaching_output_waits_until_its_last_in_progress_delivery_finishes()
            }
        }
    }
}
pub mod router_mapping {
    pub async fn temporary_mapping_retries_discovery_and_renewal_without_duplicates() {
        crate::router_mapping::lifecycle::tests::temporary_mapping_retries_discovery_and_renewal_without_duplicates().await
    }
    pub async fn unsupported_lookup_and_lost_allocation_do_not_create_extra_leases_after_restart() {
        crate::router_mapping::lifecycle::tests::unsupported_lookup_and_lost_allocation_do_not_create_extra_leases_after_restart().await
    }
    pub async fn expired_mapping_is_withdrawn_and_shutdown_cancels_read_only_requests() {
        crate::router_mapping::lifecycle::tests::expired_mapping_is_withdrawn_and_shutdown_cancels_read_only_requests().await
    }
    pub async fn selects_another_wan_service_after_an_empty_external_address() -> anyhow::Result<()>
    {
        crate::router_mapping::selects_another_wan_service_after_an_empty_external_address().await
    }
    pub fn rejects_shared_private_and_special_router_addresses() {
        crate::router_mapping::rejects_shared_private_and_special_router_addresses()
    }
    #[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
    pub async fn selected_physical_adapter_discovers_upnp_gateway() -> anyhow::Result<()> {
        crate::router_mapping::selected_physical_adapter_discovers_upnp_gateway().await
    }
    #[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
    pub async fn physical_router_reuses_a_temporary_port_after_release() -> anyhow::Result<()> {
        crate::router_mapping::physical_router_reuses_a_temporary_port_after_release().await
    }
    pub async fn requests_a_temporary_udp_lease_and_releases_the_granted_port() {
        crate::router_mapping::requests_a_temporary_udp_lease_and_releases_the_granted_port().await
    }
}
pub mod session {
    pub mod tests {
        pub fn automatic_admission_waits_for_command_capacity() {
            crate::session::tests::automatic_admission_waits_for_command_capacity()
        }
    }
}
pub mod udp_source_retry_tests {
    #[cfg(all(feature = "test-support", windows))]
    pub fn one_retry_keeps_the_datagram_and_propagates_the_second_result() {
        crate::udp_source_retry_tests::one_retry_keeps_the_datagram_and_propagates_the_second_result(
        )
    }
    #[cfg(all(feature = "test-support", windows))]
    pub fn no_retry_after_a_success_or_an_ineligible_failure() {
        crate::udp_source_retry_tests::no_retry_after_a_success_or_an_ineligible_failure()
    }
    #[cfg(all(feature = "test-support", windows))]
    pub fn no_retry_when_the_route_lookup_fails_or_selects_another_address() {
        crate::udp_source_retry_tests::no_retry_when_the_route_lookup_fails_or_selects_another_address()
    }
    #[cfg(all(feature = "test-support", windows))]
    pub fn native_loopback_retry_preserves_source_ip_and_port() -> std::io::Result<()> {
        crate::udp_source_retry_tests::native_loopback_retry_preserves_source_ip_and_port()
    }
    #[cfg(all(feature = "test-support", windows))]
    pub fn native_retry_preserves_each_of_two_local_interface_routes() -> anyhow::Result<()> {
        crate::udp_source_retry_tests::native_retry_preserves_each_of_two_local_interface_routes()
    }
}
pub mod voice_timing_fixture {
    pub fn timing_export_replaces_session_ids_and_reports_incomplete_traces() {
        crate::voice_timing_fixture::timing_export_replaces_session_ids_and_reports_incomplete_traces()
    }
    pub fn busy_or_full_trace_does_not_block_audio_and_reports_its_own_losses() {
        crate::voice_timing_fixture::busy_or_full_trace_does_not_block_audio_and_reports_its_own_losses()
    }
    pub mod transport {
        pub fn transport_export_preserves_route_ordinals_and_reports_dropped_samples() {
            crate::voice_timing_fixture::transport::transport_export_preserves_route_ordinals_and_reports_dropped_samples()
        }
    }
}
pub mod vpn_bypass {
    #[cfg(all(feature = "test-support", windows))]
    pub fn old_settings_keep_vpn_bypass_enabled_but_require_manual_choice() -> anyhow::Result<()> {
        crate::vpn_bypass::old_settings_keep_vpn_bypass_enabled_but_require_manual_choice()
    }
    #[cfg(all(feature = "test-support", any(windows, target_os = "linux")))]
    pub async fn unavailable_physical_adapter_blocks_direct_quic() -> anyhow::Result<()> {
        crate::vpn_bypass::unavailable_physical_adapter_blocks_direct_quic().await
    }
    pub mod linux {
        #[cfg(target_os = "linux")]
        pub fn linux_quic_and_upnp_sockets_are_bound_in_the_kernel() -> anyhow::Result<()> {
            crate::vpn_bypass::linux::linux_quic_and_upnp_sockets_are_bound_in_the_kernel()
        }
    }
}
