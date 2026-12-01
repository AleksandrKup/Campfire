pub(super) use crate::storage::install_fixture_host;
mod binding {
    use super::install_fixture_host;
    #[cfg(all(test, windows))]
    #[tokio::test]
    #[ignore = "Requires a connected physical adapter for the direct QUIC check"]
    async fn selected_physical_adapter_carries_direct_quic() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::binding::selected_physical_adapter_carries_direct_quic()
            .await
    }
    mod tests {
        use super::install_fixture_host;
        #[tokio::test]
        async fn both_profile_services_accept_the_saved_address_after_rebinding_the_same_key()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::binding::tests::both_profile_services_accept_the_saved_address_after_rebinding_the_same_key().await
        }
        #[tokio::test]
        async fn occupied_ports_and_unreadable_or_future_configuration_never_silently_change_address()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::binding::tests::occupied_ports_and_unreadable_or_future_configuration_never_silently_change_address().await
        }
    }
}
mod connection_status {
    use super::install_fixture_host;
    mod direct_cadence {
        use super::install_fixture_host;
        #[test]
        fn progress_intervals_exclude_a_preexisting_counter_baseline_and_idle_tail() {
            install_fixture_host();
            campfire_networking::fixture_cases::connection_status::direct_cadence::progress_intervals_exclude_a_preexisting_counter_baseline_and_idle_tail()
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        #[ignore = "20-second direct loopback datagram cadence check"]
        async fn paced_direct_datagrams_report_same_pc_delivery_gaps() -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::connection_status::direct_cadence::paced_direct_datagrams_report_same_pc_delivery_gaps().await
        }
    }
    mod loss {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn traffic_window_expires_old_loss_and_idle_is_not_zero_percent() {
                install_fixture_host();
                campfire_networking::fixture_cases::connection_status::loss::tests::traffic_window_expires_old_loss_and_idle_is_not_zero_percent()
            }
            #[test]
            fn sparse_traffic_counter_resets_and_delayed_loss_never_produce_invalid_rates() {
                install_fixture_host();
                campfire_networking::fixture_cases::connection_status::loss::tests::sparse_traffic_counter_resets_and_delayed_loss_never_produce_invalid_rates()
            }
        }
    }
    mod tests {
        use super::install_fixture_host;
        #[tokio::test]
        async fn real_loopback_traffic_populates_transport_statistics() -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::connection_status::tests::real_loopback_traffic_populates_transport_statistics().await
        }
        #[test]
        fn replacing_connection_or_selected_path_discards_old_loss_samples() {
            install_fixture_host();
            campfire_networking::fixture_cases::connection_status::tests::replacing_connection_or_selected_path_discards_old_loss_samples()
        }
    }
}
mod contacts {
    use super::install_fixture_host;
    mod direct_messages {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[tokio::test]
            async fn direct_delivery_requires_the_matching_receipt_and_a_durable_confirmation()
            -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::contacts::direct_messages::tests::direct_delivery_requires_the_matching_receipt_and_a_durable_confirmation().await
            }
            #[test]
            fn offline_direct_text_stays_pending_and_confirms_on_retry_with_the_same_id()
            -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::contacts::direct_messages::tests::offline_direct_text_stays_pending_and_confirms_on_retry_with_the_same_id()
            }
            #[test]
            fn only_the_friend_can_send_and_duplicate_wire_messages_keep_one_record()
            -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::contacts::direct_messages::tests::only_the_friend_can_send_and_duplicate_wire_messages_keep_one_record()
            }
        }
    }
    mod local_network_tests {
        use super::install_fixture_host;
        #[test]
        fn direct_contact_service_authenticates_presence_and_calls_without_external_services()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::contacts::local_network_tests::direct_contact_service_authenticates_presence_and_calls_without_external_services()
        }
        #[test]
        fn saved_friend_address_authenticates_after_contact_service_restart() -> anyhow::Result<()>
        {
            install_fixture_host();
            campfire_networking::fixture_cases::contacts::local_network_tests::saved_friend_address_authenticates_after_contact_service_restart()
        }
    }
    mod presence {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn a_delayed_incoming_ping_cannot_restore_online_after_a_confirmed_invisible_status() {
                install_fixture_host();
                campfire_networking::fixture_cases::contacts::presence::tests::a_delayed_incoming_ping_cannot_restore_online_after_a_confirmed_invisible_status()
            }
        }
    }
    mod protocol {
        use super::install_fixture_host;
        mod mutation_tests {
            use super::install_fixture_host;
            #[tokio::test]
            async fn contact_frame_mutations_keep_json_and_size_boundaries() {
                install_fixture_host();
                campfire_networking::fixture_cases::contacts::protocol::mutation_tests::contact_frame_mutations_keep_json_and_size_boundaries().await
            }
            #[tokio::test]
            #[ignore = "Explicit 100000-case contact parser campaign; no connections"]
            async fn extended_contact_parser_mutation_campaign() {
                install_fixture_host();
                campfire_networking::fixture_cases::contacts::protocol::mutation_tests::extended_contact_parser_mutation_campaign().await
            }
        }
    }
    mod tests {
        use super::install_fixture_host;
        #[test]
        fn shared_udp_port_keeps_contacts_available_before_during_and_after_a_room()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::contacts::tests::shared_udp_port_keeps_contacts_available_before_during_and_after_a_room()
        }
        #[test]
        fn call_metadata_preserves_legacy_contact_messages() {
            install_fixture_host();
            campfire_networking::fixture_cases::contacts::tests::call_metadata_preserves_legacy_contact_messages()
        }
        #[test]
        fn readable_address_name_preserves_contact_wire_format() {
            install_fixture_host();
            campfire_networking::fixture_cases::contacts::tests::readable_address_name_preserves_contact_wire_format()
        }
        #[test]
        fn removing_a_friend_revokes_the_saved_token_and_stops_presence_updates() {
            install_fixture_host();
            campfire_networking::fixture_cases::contacts::tests::removing_a_friend_revokes_the_saved_token_and_stops_presence_updates()
        }
        #[test]
        fn friends_presence_is_authenticated_and_survives_outside_rooms() {
            install_fixture_host();
            campfire_networking::fixture_cases::contacts::tests::friends_presence_is_authenticated_and_survives_outside_rooms()
        }
    }
}
mod errors {
    use super::install_fixture_host;
    mod tests {
        use super::install_fixture_host;
        #[tokio::test]
        async fn room_status_explains_a_mismatched_application_protocol() {
            install_fixture_host();
            campfire_networking::fixture_cases::errors::tests::room_status_explains_a_mismatched_application_protocol().await
        }
        #[tokio::test]
        async fn an_explicit_friend_call_reports_the_version_mismatch() {
            install_fixture_host();
            campfire_networking::fixture_cases::errors::tests::an_explicit_friend_call_reports_the_version_mismatch().await
        }
        #[test]
        fn causes_survive_context_and_remote_reasons_are_not_shown() {
            install_fixture_host();
            campfire_networking::fixture_cases::errors::tests::causes_survive_context_and_remote_reasons_are_not_shown()
        }
        #[tokio::test]
        async fn a_transport_deadline_is_reported_as_a_timeout_without_private_context() {
            install_fixture_host();
            campfire_networking::fixture_cases::errors::tests::a_transport_deadline_is_reported_as_a_timeout_without_private_context().await
        }
        #[tokio::test]
        async fn missing_route_and_self_connection_are_distinguished() {
            install_fixture_host();
            campfire_networking::fixture_cases::errors::tests::missing_route_and_self_connection_are_distinguished().await
        }
        #[tokio::test]
        async fn a_refused_connection_is_not_reported_as_a_version_mismatch() {
            install_fixture_host();
            campfire_networking::fixture_cases::errors::tests::a_refused_connection_is_not_reported_as_a_version_mismatch().await
        }
        #[tokio::test]
        async fn different_application_protocols_report_an_incompatible_build() {
            install_fixture_host();
            campfire_networking::fixture_cases::errors::tests::different_application_protocols_report_an_incompatible_build().await
        }
    }
}
mod event_queue {
    use super::install_fixture_host;
    mod tests {
        use super::install_fixture_host;
        #[test]
        fn applies_backpressure_and_can_shut_down_with_a_full_queue() {
            install_fixture_host();
            campfire_networking::fixture_cases::event_queue::tests::applies_backpressure_and_can_shut_down_with_a_full_queue()
        }
    }
}
mod files {
    use super::install_fixture_host;
    mod batch {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[tokio::test]
            async fn a_failed_batch_keeps_sources_and_existing_offers_and_removes_new_snapshots() {
                install_fixture_host();
                campfire_networking::fixture_cases::files::batch::tests::a_failed_batch_keeps_sources_and_existing_offers_and_removes_new_snapshots().await
            }
        }
    }
    mod progress {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn cancellation_cannot_report_a_committed_file_as_cancelled() {
                install_fixture_host();
                campfire_networking::fixture_cases::files::progress::tests::cancellation_cannot_report_a_committed_file_as_cancelled()
            }
        }
    }
    mod published {
        use super::install_fixture_host;
        mod scope_tests {
            use super::install_fixture_host;
            #[tokio::test]
            async fn restores_only_the_rooms_own_published_attachments() {
                install_fixture_host();
                campfire_networking::fixture_cases::files::published::scope_tests::restores_only_the_rooms_own_published_attachments().await
            }
        }
    }
    mod resume_tests {
        use super::install_fixture_host;
        #[tokio::test]
        async fn a_long_outgoing_snapshot_survives_restart_and_keeps_older_downloads_visible() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::a_long_outgoing_snapshot_survives_restart_and_keeps_older_downloads_visible().await
        }
        #[tokio::test]
        async fn restoring_outgoing_files_skips_an_oversized_descriptor_and_keeps_the_next_offer() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::restoring_outgoing_files_skips_an_oversized_descriptor_and_keeps_the_next_offer().await
        }
        #[tokio::test]
        async fn long_unicode_names_fit_windows_and_previously_valid_names_stay_stable() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::long_unicode_names_fit_windows_and_previously_valid_names_stay_stable().await
        }
        #[tokio::test]
        async fn interrupted_transfer_resumes_a_saved_prefix_and_excludes_it_from_transfer_speed() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::interrupted_transfer_resumes_a_saved_prefix_and_excludes_it_from_transfer_speed().await
        }
        #[tokio::test]
        async fn zero_offset_starts_a_new_file_and_missing_offset_preserves_a_saved_prefix() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::zero_offset_starts_a_new_file_and_missing_offset_preserves_a_saved_prefix().await
        }
        #[tokio::test]
        async fn receiving_a_long_unicode_filename_publishes_and_keeps_an_existing_copy() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::receiving_a_long_unicode_filename_publishes_and_keeps_an_existing_copy().await
        }
        #[tokio::test]
        async fn corrupt_prefix_is_discarded_and_invalid_offsets_preserve_the_existing_partial() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::corrupt_prefix_is_discarded_and_invalid_offsets_preserve_the_existing_partial().await
        }
        #[tokio::test]
        async fn concurrent_downloads_and_final_file_races_never_overwrite_completed_data() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::concurrent_downloads_and_final_file_races_never_overwrite_completed_data().await
        }
        #[tokio::test]
        async fn explicit_cancellation_discards_a_preexisting_prefix_and_does_not_create_a_final_file()
         {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::explicit_cancellation_discards_a_preexisting_prefix_and_does_not_create_a_final_file().await
        }
        #[tokio::test]
        async fn real_quic_sender_resumes_an_interruption_and_accepts_an_explicit_zero_offset()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::real_quic_sender_resumes_an_interruption_and_accepts_an_explicit_zero_offset().await
        }
        #[tokio::test]
        async fn cancelling_one_upload_does_not_interrupt_another_recipient() -> anyhow::Result<()>
        {
            install_fixture_host();
            campfire_networking::fixture_cases::files::resume_tests::cancelling_one_upload_does_not_interrupt_another_recipient().await
        }
    }
    mod tests {
        use super::install_fixture_host;
        #[test]
        fn local_outgoing_preview_lookup_keeps_received_and_outgoing_separate_and_rejects_traversal()
         {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::local_outgoing_preview_lookup_keeps_received_and_outgoing_separate_and_rejects_traversal()
        }
        #[tokio::test]
        async fn offline_integrity_check_detects_same_size_corruption_without_changing_files() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::offline_integrity_check_detects_same_size_corruption_without_changing_files().await
        }
        #[tokio::test]
        async fn cancellation_waits_for_in_flight_file_creation_before_cleanup() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::cancellation_waits_for_in_flight_file_creation_before_cleanup().await
        }
        #[tokio::test]
        async fn cancellation_interrupts_a_stalled_partial_file_and_removes_it() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::cancellation_interrupts_a_stalled_partial_file_and_removes_it().await
        }
        #[tokio::test]
        async fn verified_download_reports_actual_bytes_and_keeps_an_existing_copy() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::verified_download_reports_actual_bytes_and_keeps_an_existing_copy().await
        }
        #[tokio::test]
        async fn corrupt_payload_never_becomes_a_downloaded_file() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::corrupt_payload_never_becomes_a_downloaded_file().await
        }
        #[test]
        fn downloaded_attachment_is_found_after_restart() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::downloaded_attachment_is_found_after_restart()
        }
        #[tokio::test]
        async fn failed_snapshot_leaves_no_attachment_directory() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::failed_snapshot_leaves_no_attachment_directory().await
        }
        #[test]
        fn hostile_names_stay_in_download_directory() {
            install_fixture_host();
            campfire_networking::fixture_cases::files::tests::hostile_names_stay_in_download_directory()
        }
    }
    mod transfer {
        use super::install_fixture_host;
        mod request_tests {
            use super::install_fixture_host;
            #[test]
            fn cancelled_partial_open_keeps_the_cancelled_progress_state() {
                install_fixture_host();
                campfire_networking::fixture_cases::files::transfer::request_tests::cancelled_partial_open_keeps_the_cancelled_progress_state()
            }
            #[tokio::test]
            async fn only_exact_eight_byte_offsets_are_accepted() {
                install_fixture_host();
                campfire_networking::fixture_cases::files::transfer::request_tests::only_exact_eight_byte_offsets_are_accepted().await
            }
        }
    }
}
mod framing {
    use super::install_fixture_host;
    mod tests {
        use super::install_fixture_host;
        #[tokio::test]
        async fn oversized_prefix_is_rejected_before_reading_an_absent_body() {
            install_fixture_host();
            campfire_networking::fixture_cases::framing::tests::oversized_prefix_is_rejected_before_reading_an_absent_body().await
        }
    }
}
mod load_profile {
    use super::install_fixture_host;
    #[test]
    #[ignore = "Explicit 11-node loopback CPU/RAM/traffic profile; no capture or microphone"]
    fn profile_eleven_peer_mesh() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::load_profile::profile_eleven_peer_mesh()
    }
    #[test]
    #[ignore = "Explicit 20-node loopback CPU/RAM/traffic profile; no capture or microphone"]
    fn profile_twenty_peer_mesh() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::load_profile::profile_twenty_peer_mesh()
    }
    #[test]
    #[ignore = "Explicit 50-node loopback CPU/RAM/traffic profile; no capture or microphone"]
    fn profile_fifty_peer_mesh() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::load_profile::profile_fifty_peer_mesh()
    }
    #[test]
    fn retaining_only_metric_counters_keeps_closed_endpoint_totals_and_exports_no_identity() {
        install_fixture_host();
        campfire_networking::fixture_cases::load_profile::retaining_only_metric_counters_keeps_closed_endpoint_totals_and_exports_no_identity()
    }
}
mod mode {
    use super::install_fixture_host;
    mod tests {
        use super::install_fixture_host;
        #[tokio::test]
        async fn direct_mode_has_no_external_lookup_or_relay_and_can_connect_by_ip()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::mode::tests::direct_mode_has_no_external_lookup_or_relay_and_can_connect_by_ip().await
        }
    }
}
mod network_resume {
    use super::install_fixture_host;
    #[cfg(windows)]
    #[test]
    #[ignore = "Isolated repeated native power-notification registration; no actual suspend"]
    fn repeated_resume_subscriptions_release_native_handles() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::network_resume::repeated_resume_subscriptions_release_native_handles()
    }
    mod tests {
        use super::install_fixture_host;
        #[test]
        fn resume_coalesces_notifications_and_retries_only_the_full_service_queue()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::network_resume::tests::resume_coalesces_notifications_and_retries_only_the_full_service_queue()
        }
    }
}
mod process_resources {
    use super::install_fixture_host;
    #[test]
    fn current_process_sampling_preserves_the_transport_report_contract() {
        install_fixture_host();
        campfire_networking::fixture_cases::process_resources::current_process_sampling_preserves_the_transport_report_contract()
    }
    #[test]
    fn current_process_thread_sampling_returns_a_live_count() {
        install_fixture_host();
        campfire_networking::fixture_cases::process_resources::current_process_thread_sampling_returns_a_live_count()
    }
    #[cfg(windows)]
    mod handle_types {
        use super::install_fixture_host;
        #[cfg(windows)]
        #[test]
        fn process_handle_categories_detect_owned_events_without_exporting_identifiers()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::process_resources::handle_types::process_handle_categories_detect_owned_events_without_exporting_identifiers()
        }
        #[cfg(windows)]
        #[test]
        #[ignore = "Explicit isolated stability check of the handle-category sampler"]
        fn repeated_snapshots_release_their_kernel_handles() -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::process_resources::handle_types::repeated_snapshots_release_their_kernel_handles()
        }
    }
}
mod reconnect_fixture {
    use super::install_fixture_host;
    mod tests {
        use super::install_fixture_host;
        #[test]
        fn incoming_attempts_keep_unresolved_identity_private_and_redact_addresses() {
            install_fixture_host();
            campfire_networking::fixture_cases::reconnect_fixture::tests::incoming_attempts_keep_unresolved_identity_private_and_redact_addresses()
        }
        #[test]
        fn incoming_control_rejects_old_other_host_and_unrelated_failure_events() {
            install_fixture_host();
            campfire_networking::fixture_cases::reconnect_fixture::tests::incoming_control_rejects_old_other_host_and_unrelated_failure_events()
        }
        #[test]
        #[ignore = "Explicit loopback room/Iroh tracing; synthetic profiles, no public network or audio devices"]
        fn native_room_trace_observes_incoming_success_and_alpn_failure() -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::reconnect_fixture::tests::native_room_trace_observes_incoming_success_and_alpn_failure()
        }
        #[test]
        fn simultaneous_dial_lifecycles_are_retained_below_the_event_limit() {
            install_fixture_host();
            campfire_networking::fixture_cases::reconnect_fixture::tests::simultaneous_dial_lifecycles_are_retained_below_the_event_limit()
        }
        #[test]
        fn a_full_reconnect_report_stays_bounded_and_counts_omitted_events() {
            install_fixture_host();
            campfire_networking::fixture_cases::reconnect_fixture::tests::a_full_reconnect_report_stays_bounded_and_counts_omitted_events()
        }
    }
}
mod room {
    use super::install_fixture_host;
    mod access {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn revocation_restore_and_generations_survive_reload_and_reject_older_decisions() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::revocation_restore_and_generations_survive_reload_and_reject_older_decisions()
            }
            #[test]
            fn access_decisions_bind_authority_room_member_state_generation_and_name() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::access_decisions_bind_authority_room_member_state_generation_and_name()
            }
            #[test]
            fn corrupted_or_future_access_files_are_never_replaced_and_close_proofs_are_small() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::corrupted_or_future_access_files_are_never_replaced_and_close_proofs_are_small()
            }
            #[test]
            fn real_quic_revocation_disconnects_the_key_rejects_its_old_permit_and_allows_a_newer_restoration()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::real_quic_revocation_disconnects_the_key_rejects_its_old_permit_and_allows_a_newer_restoration()
            }
            #[test]
            fn a_handshake_batch_never_persists_a_partial_or_conflicting_policy() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::a_handshake_batch_never_persists_a_partial_or_conflicting_policy()
            }
            #[test]
            fn profile_access_restore_keeps_newer_local_decisions_and_rejects_modified_records() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::profile_access_restore_keeps_newer_local_decisions_and_rejects_modified_records()
            }
            #[test]
            fn startup_can_learn_a_newer_restoration_but_an_active_room_does_not_wait_on_revocation()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::startup_can_learn_a_newer_restoration_but_an_active_room_does_not_wait_on_revocation()
            }
            #[test]
            fn an_unavailable_backup_path_cannot_split_live_and_persisted_access_policy() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::an_unavailable_backup_path_cannot_split_live_and_persisted_access_policy()
            }
            #[cfg(windows)]
            #[test]
            fn a_failed_authoritative_file_replacement_keeps_access_memory_and_disk_unchanged() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::access::tests::a_failed_authoritative_file_replacement_keeps_access_memory_and_disk_unchanged()
            }
        }
    }
    mod admission {
        use super::install_fixture_host;
        mod delegation_tests {
            use super::install_fixture_host;
            #[test]
            fn delegated_permit_binds_issuer_certificate_target_and_expiry_while_legacy_permits_still_work()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::delegated_permit_binds_issuer_certificate_target_and_expiry_while_legacy_permits_still_work()
            }
            #[test]
            fn revoking_an_organizer_invalidates_delegated_permits_without_marking_the_guest_revoked()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::revoking_an_organizer_invalidates_delegated_permits_without_marking_the_guest_revoked()
            }
            #[tokio::test]
            async fn revocation_during_pending_approval_cannot_persist_or_issue_a_new_guest_permit()
            {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::revocation_during_pending_approval_cannot_persist_or_issue_a_new_guest_permit().await
            }
            #[test]
            fn removing_admission_power_keeps_the_organizer_membership_lease_but_access_revocation_does_not()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::removing_admission_power_keeps_the_organizer_membership_lease_but_access_revocation_does_not()
            }
            #[test]
            fn private_calls_cannot_delegate_admission_or_use_a_public_room_delegated_permit() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::private_calls_cannot_delegate_admission_or_use_a_public_room_delegated_permit()
            }
            #[tokio::test]
            async fn accepting_a_valid_delegated_permit_does_not_reissue_or_launder_its_authority()
            {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::accepting_a_valid_delegated_permit_does_not_reissue_or_launder_its_authority().await
            }
            #[tokio::test]
            async fn organizer_approval_requires_confirmation_after_revocation_regrant_and_restart()
            {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::organizer_approval_requires_confirmation_after_revocation_regrant_and_restart().await
            }
            #[tokio::test]
            async fn renewal_in_the_same_epoch_preserves_saved_approval_after_restart() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::renewal_in_the_same_epoch_preserves_saved_approval_after_restart().await
            }
            #[test]
            fn legacy_approvals_belong_only_to_the_creator_and_unknown_formats_fail_closed() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::legacy_approvals_belong_only_to_the_creator_and_unknown_formats_fail_closed()
            }
            #[tokio::test]
            async fn revocation_and_regrant_while_approval_is_pending_requires_a_new_request() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::revocation_and_regrant_while_approval_is_pending_requires_a_new_request().await
            }
            #[tokio::test]
            async fn importing_another_organizer_identity_cannot_reuse_local_approvals_from_the_same_epoch()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::delegation_tests::importing_another_organizer_identity_cannot_reuse_local_approvals_from_the_same_epoch().await
            }
        }
        mod tests {
            use super::install_fixture_host;
            #[tokio::test]
            async fn an_invitation_expiring_while_approval_is_pending_does_not_save_access() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::tests::an_invitation_expiring_while_approval_is_pending_does_not_save_access().await
            }
            #[test]
            fn permits_bind_host_room_member_version_signature_and_expiration() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::admission::tests::permits_bind_host_room_member_version_signature_and_expiration()
            }
        }
    }
    mod admission_tests {
        use super::install_fixture_host;
        #[test]
        fn automatic_invitation_waits_for_an_offline_participant_and_admits_without_owner() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::admission_tests::automatic_invitation_waits_for_an_offline_participant_and_admits_without_owner()
        }
        #[test]
        fn approval_is_required_for_a_new_key_and_survives_host_and_guest_restart() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::admission_tests::approval_is_required_for_a_new_key_and_survives_host_and_guest_restart()
        }
        #[test]
        fn closing_before_approval_releases_the_request_for_the_same_key() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::admission_tests::closing_before_approval_releases_the_request_for_the_same_key()
        }
        #[test]
        fn signed_admission_forms_a_mesh_and_cannot_be_bypassed_via_a_neighbor() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::admission_tests::signed_admission_forms_a_mesh_and_cannot_be_bypassed_via_a_neighbor()
        }
    }
    mod avatar_tests {
        use super::install_fixture_host;
        #[test]
        fn room_avatars_are_requested_by_digest_and_follow_the_authenticated_member() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::avatar_tests::room_avatars_are_requested_by_digest_and_follow_the_authenticated_member()
        }
    }
    mod connections {
        use super::install_fixture_host;
        mod pending {
            use super::install_fixture_host;
            mod tests {
                use super::install_fixture_host;
                #[tokio::test]
                async fn stale_completion_cannot_remove_a_replacement_and_acceptance_does_not_abort_setup()
                 {
                    install_fixture_host();
                    campfire_networking::fixture_cases::room::connections::pending::tests::stale_completion_cannot_remove_a_replacement_and_acceptance_does_not_abort_setup().await
                }
                #[tokio::test]
                async fn leaving_the_room_cancels_every_unaccepted_worker() {
                    install_fixture_host();
                    campfire_networking::fixture_cases::room::connections::pending::tests::leaving_the_room_cancels_every_unaccepted_worker().await
                }
            }
        }
        mod transport {
            use super::install_fixture_host;
            mod one_way_fixture {
                use super::install_fixture_host;
                #[tokio::test]
                #[ignore = "Controlled loss of only the listener's UDP replies on a fixed local QUIC path"]
                async fn classify_the_handshakes_when_only_the_return_direction_is_lost()
                -> anyhow::Result<()> {
                    install_fixture_host();
                    campfire_networking::fixture_cases::room::connections::transport::one_way_fixture::classify_the_handshakes_when_only_the_return_direction_is_lost().await
                }
            }
            mod tests {
                use super::install_fixture_host;
                #[tokio::test]
                async fn a_silent_transport_expires_and_a_fresh_attempt_remains_usable()
                -> anyhow::Result<()> {
                    install_fixture_host();
                    campfire_networking::fixture_cases::room::connections::transport::tests::a_silent_transport_expires_and_a_fresh_attempt_remains_usable().await
                }
            }
        }
    }
    mod delegations {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn admission_delegation_revocation_survives_restart_and_blocks_old_certificates() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::admission_delegation_revocation_survives_restart_and_blocks_old_certificates()
            }
            #[test]
            fn delegation_binds_every_permission_field_and_rejects_other_signers() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::delegation_binds_every_permission_field_and_rejects_other_signers()
            }
            #[test]
            fn delegation_batches_are_atomic_and_expired_certificates_never_grant_admission() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::delegation_batches_are_atomic_and_expired_certificates_never_grant_admission()
            }
            #[test]
            fn renewing_admission_permissions_keeps_existing_permits_but_revocation_does_not() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::renewing_admission_permissions_keeps_existing_permits_but_revocation_does_not()
            }
            #[cfg(windows)]
            #[test]
            fn permission_commit_cannot_diverge_on_backup_or_authoritative_file_write_errors() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::permission_commit_cannot_diverge_on_backup_or_authoritative_file_write_errors()
            }
            #[test]
            fn real_quic_organizer_admits_a_new_key_after_creator_stops_and_preserves_chat_and_voice()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::real_quic_organizer_admits_a_new_key_after_creator_stops_and_preserves_chat_and_voice()
            }
            #[test]
            fn real_quic_revoking_admission_power_invalidates_guest_permit_and_creator_can_reconfirm_it()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::real_quic_revoking_admission_power_invalidates_guest_permit_and_creator_can_reconfirm_it()
            }
            #[test]
            fn restoring_older_delegations_cannot_restore_revoked_power_and_tampering_is_atomic() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::restoring_older_delegations_cannot_restore_revoked_power_and_tampering_is_atomic()
            }
            #[test]
            fn real_quic_pending_request_closes_when_the_organizer_loses_admission_power() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::real_quic_pending_request_closes_when_the_organizer_loses_admission_power()
            }
            #[test]
            fn real_quic_an_offline_assigned_organizer_learns_its_certificate_without_creator_or_old_permit()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::delegations::tests::real_quic_an_offline_assigned_organizer_learns_its_certificate_without_creator_or_old_permit()
            }
        }
    }
    mod discovery {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn reverse_dial_waits_for_the_preferred_direction_without_resetting_on_new_rosters() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::reverse_dial_waits_for_the_preferred_direction_without_resetting_on_new_rosters()
            }
            #[test]
            fn a_selected_direct_path_fits_even_when_the_advertised_list_is_full() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::a_selected_direct_path_fits_even_when_the_advertised_list_is_full()
            }
            #[test]
            fn a_network_change_retries_confirmed_routes_without_promoting_untrusted_hints_or_writing_data()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::a_network_change_retries_confirmed_routes_without_promoting_untrusted_hints_or_writing_data()
            }
            #[test]
            fn only_authenticated_routes_are_persisted_and_cache_cannot_cross_rooms_or_future_versions()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::only_authenticated_routes_are_persisted_and_cache_cannot_cross_rooms_or_future_versions()
            }
            #[test]
            fn retries_use_backoff_and_give_untried_candidates_a_turn_without_dialing_self() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::retries_use_backoff_and_give_untried_candidates_a_turn_without_dialing_self()
            }
            #[test]
            fn fresh_roster_routes_shorten_backoff_without_retrying_an_unchanged_address() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::fresh_roster_routes_shorten_backoff_without_retrying_an_unchanged_address()
            }
            #[test]
            fn fresh_roster_routes_take_precedence_in_a_full_saved_address_list() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::fresh_roster_routes_take_precedence_in_a_full_saved_address_list()
            }
            #[test]
            fn discovery_roster_fits_the_control_frame_with_fifty_active_voice_listeners() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::discovery_roster_fits_the_control_frame_with_fifty_active_voice_listeners()
            }
            #[test]
            fn stale_and_oversized_caches_are_bounded_and_do_not_replace_future_data() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::stale_and_oversized_caches_are_bounded_and_do_not_replace_future_data()
            }
            #[test]
            fn large_confirmed_route_sets_are_saved_within_the_readable_file_budget() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery::tests::large_confirmed_route_sets_are_saved_within_the_readable_file_budget()
            }
        }
    }
    mod discovery_tests {
        use super::install_fixture_host;
        #[test]
        fn a_creator_with_a_new_port_recovers_an_admitted_member_on_their_saved_route() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::a_creator_with_a_new_port_recovers_an_admitted_member_on_their_saved_route()
        }
        #[test]
        fn admitted_peers_recover_after_individual_and_simultaneous_restarts_without_the_creator() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::admitted_peers_recover_after_individual_and_simultaneous_restarts_without_the_creator()
        }
        #[test]
        fn lower_key_guest_can_dial_the_other_guest_while_both_see_the_creator() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::lower_key_guest_can_dial_the_other_guest_while_both_see_the_creator()
        }
        #[test]
        fn three_clients_recover_after_a_temporary_admission_refusal_without_restart() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::three_clients_recover_after_a_temporary_admission_refusal_without_restart()
        }
        #[test]
        fn surviving_mesh_recovers_one_dropped_edge_without_restarting_members() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::surviving_mesh_recovers_one_dropped_edge_without_restarting_members()
        }
        #[test]
        fn resume_notifications_keep_the_live_room_and_voice_route() -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::resume_notifications_keep_the_live_room_and_voice_route()
        }
        #[test]
        fn a_resumed_creator_recovers_a_returning_member_without_changing_its_own_address() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::a_resumed_creator_recovers_a_returning_member_without_changing_its_own_address()
        }
        #[test]
        fn restarted_creator_reaches_an_admitted_peer_that_advertised_a_stale_address()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::restarted_creator_reaches_an_admitted_peer_that_advertised_a_stale_address()
        }
        #[test]
        #[ignore = "Repeated synthetic recovery with redacted setup-phase snapshots; no real devices"]
        fn repeated_creator_resume_reports_setup_phases() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::repeated_creator_resume_reports_setup_phases()
        }
        #[test]
        #[ignore = "Compare the production guest dial with a listener-only guest during reverse recovery"]
        fn reverse_recovery_with_and_without_guest_dial() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::reverse_recovery_with_and_without_guest_dial()
        }
        #[test]
        #[ignore = "Repeated native QUIC restart/resume regression; synthetic peers only"]
        fn repeated_creator_resume_with_returning_member() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::repeated_creator_resume_with_returning_member()
        }
        #[tokio::test]
        async fn network_change_closes_stalled_handshakes_and_starts_a_fresh_attempt()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::network_change_closes_stalled_handshakes_and_starts_a_fresh_attempt().await
        }
        #[cfg(windows)]
        #[tokio::test]
        #[ignore = "Verifies a supplied saved invitation against the user's running room through the selected LAN adapter"]
        async fn saved_invitation_authenticates_room_using_only_its_public_route()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::room::discovery_tests::saved_invitation_authenticates_room_using_only_its_public_route().await
        }
        mod background_failures {
            use super::install_fixture_host;
            #[test]
            fn an_offline_discovery_peer_does_not_report_room_failure_while_the_creator_is_connected()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::background_failures::an_offline_discovery_peer_does_not_report_room_failure_while_the_creator_is_connected()
            }
        }
        #[cfg(windows)]
        mod process_restart {
            use super::install_fixture_host;
            #[cfg(windows)]
            #[test]
            #[ignore = "Windows isolated process restart, chat/file/voice over local QUIC; no audio devices"]
            fn native_process_restart_keeps_identity_and_recovers_chat_files_and_voice()
            -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::process_restart::native_process_restart_keeps_identity_and_recovers_chat_files_and_voice()
            }
            #[cfg(windows)]
            #[test]
            #[ignore = "Internal room process helper; invoke the parent restart test"]
            fn room_process_child() -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::process_restart::room_process_child()
            }
        }
        mod rebind_control {
            use super::install_fixture_host;
            #[tokio::test]
            #[ignore = "Native direct-only QUIC restart/rebind A/B; synthetic peers, no room admission"]
            async fn saved_and_current_routes_after_network_change() -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::rebind_control::saved_and_current_routes_after_network_change().await
            }
            #[tokio::test]
            #[ignore = "Isolated fresh native endpoint pairs with and without host network notification"]
            async fn fresh_pairs_compare_network_change_after_guest_rebind() -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::rebind_control::fresh_pairs_compare_network_change_after_guest_rebind().await
            }
            #[tokio::test]
            #[ignore = "Calibrate transport counters on two synthetic endpoints and a local silent UDP socket"]
            async fn silent_route_distinguishes_outgoing_bytes_from_listener_activity()
            -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::rebind_control::silent_route_distinguishes_outgoing_bytes_from_listener_activity().await
            }
        }
        mod return_destinations {
            use super::install_fixture_host;
            #[test]
            fn obsolete_destination_counts_only_the_bound_guests_datagrams() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::return_destinations::obsolete_destination_counts_only_the_bound_guests_datagrams()
            }
        }
        mod return_transmits {
            use super::install_fixture_host;
            #[test]
            fn reads_direct_paths_with_and_without_a_requested_source() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::return_transmits::reads_direct_paths_with_and_without_a_requested_source()
            }
            #[cfg(windows)]
            #[test]
            fn windows_udp_send_can_report_success_after_a_socket_error() -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::return_transmits::windows_udp_send_can_report_success_after_a_socket_error()
            }
            mod send_errors {
                use super::install_fixture_host;
                #[test]
                fn classifies_the_failed_transmit_independently_of_success_events() {
                    install_fixture_host();
                    campfire_networking::fixture_cases::room::discovery_tests::return_transmits::send_errors::classifies_the_failed_transmit_independently_of_success_events()
                }
            }
        }
        mod reverse_tuple {
            use super::install_fixture_host;
            #[test]
            #[ignore = "Inspect the incoming QUIC tuple and compare ordinary UDP on its exact ports after room closure"]
            fn listener_handshake_and_post_close_udp() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::reverse_tuple::listener_handshake_and_post_close_udp()
            }
        }
        mod strict_udp {
            use super::install_fixture_host;
            #[cfg(windows)]
            #[test]
            fn distinguishes_native_rejection_from_delivery_for_both_source_modes()
            -> std::io::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::strict_udp::distinguishes_native_rejection_from_delivery_for_both_source_modes()
            }
            #[test]
            fn counts_distinct_returned_segments_and_checks_their_source() -> std::io::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::strict_udp::counts_distinct_returned_segments_and_checks_their_source()
            }
            #[test]
            fn bounds_replay_without_changing_original_segmentation() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::discovery_tests::strict_udp::bounds_replay_without_changing_original_segmentation()
            }
        }
    }
    mod event_bridge {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn room_messages_are_saved_before_delivery_and_replays_do_not_duplicate_history() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::event_bridge::tests::room_messages_are_saved_before_delivery_and_replays_do_not_duplicate_history()
            }
        }
    }
    mod invitation_tests {
        use super::install_fixture_host;
        #[test]
        fn expiration_blocks_new_keys_renewal_reaches_peers_and_approved_keys_can_return() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::invitation_tests::expiration_blocks_new_keys_renewal_reaches_peers_and_approved_keys_can_return()
        }
    }
    mod invitations {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn invitation_deadline_is_signed_and_renewal_keeps_the_room_identity() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::invitations::tests::invitation_deadline_is_signed_and_renewal_keeps_the_room_identity()
            }
        }
    }
    mod load_tests {
        use super::install_fixture_host;
        mod resource_soak {
            use super::install_fixture_host;
            #[test]
            #[ignore = "Explicit repeated loopback sessions and current-process resource sampling; no real devices"]
            fn repeated_sessions_release_transport_resources() -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::load_tests::resource_soak::repeated_sessions_release_transport_resources()
            }
        }
    }
    mod pins {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn removal_survives_restart_and_rejects_a_replayed_pin() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::pins::tests::removal_survives_restart_and_rejects_a_replayed_pin()
            }
            #[test]
            fn signature_covers_room_author_message_state_generation_and_creator() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::pins::tests::signature_covers_room_author_message_state_generation_and_creator()
            }
            #[test]
            fn corrupt_or_newer_pin_files_stop_loading_without_overwriting_data() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::pins::tests::corrupt_or_newer_pin_files_stop_loading_without_overwriting_data()
            }
            #[test]
            fn real_quic_shares_pins_with_late_joiners_and_rejects_changes_from_a_guest() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::pins::tests::real_quic_shares_pins_with_late_joiners_and_rejects_changes_from_a_guest()
            }
            #[test]
            fn an_invalid_or_conflicting_batch_cannot_persist_its_valid_prefix() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::pins::tests::an_invalid_or_conflicting_batch_cannot_persist_its_valid_prefix()
            }
            #[cfg(windows)]
            #[test]
            fn shared_pin_commit_has_one_authoritative_file_and_failed_replacement_keeps_state() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::pins::tests::shared_pin_commit_has_one_authoritative_file_and_failed_replacement_keeps_state()
            }
        }
    }
    mod private_calls {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn private_call_members_are_signed_and_do_not_change_shared_room_identifiers() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::private_calls::tests::private_call_members_are_signed_and_do_not_change_shared_room_identifiers()
            }
            #[test]
            fn real_quic_private_call_admits_invited_keys_and_rejects_an_outsider_at_both_neighbors()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::private_calls::tests::real_quic_private_call_admits_invited_keys_and_rejects_an_outsider_at_both_neighbors()
            }
        }
    }
    mod protocol {
        use super::install_fixture_host;
        mod mutation_tests {
            use super::install_fixture_host;
            #[test]
            fn invitations_require_direct_routes_for_the_host_and_any_other_entry_point()
            -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::protocol::mutation_tests::invitations_require_direct_routes_for_the_host_and_any_other_entry_point()
            }
            #[tokio::test]
            async fn room_frame_and_signed_invitation_mutations_keep_parser_invariants() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::protocol::mutation_tests::room_frame_and_signed_invitation_mutations_keep_parser_invariants().await
            }
            #[tokio::test]
            #[ignore = "Explicit 100000-case room/invitation campaign; no connections"]
            async fn extended_room_parser_mutation_campaign() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::protocol::mutation_tests::extended_room_parser_mutation_campaign().await
            }
        }
        mod prefix_tests {
            use super::install_fixture_host;
            #[test]
            fn the_stable_prefix_preserves_the_signed_room_and_rejects_numbered_prefixes() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::protocol::prefix_tests::the_stable_prefix_preserves_the_signed_room_and_rejects_numbered_prefixes()
            }
            #[test]
            fn the_stable_prefix_still_checks_the_internal_version_and_signature() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::protocol::prefix_tests::the_stable_prefix_still_checks_the_internal_version_and_signature()
            }
        }
    }
    mod recent_messages {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn replay_uses_the_latest_revision_and_a_deleted_message_never_restores_its_body() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::recent_messages::tests::replay_uses_the_latest_revision_and_a_deleted_message_never_restores_its_body()
            }
            #[test]
            fn replay_is_bounded_keeps_ids_and_never_discloses_older_messages_to_a_new_recipient() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::recent_messages::tests::replay_is_bounded_keeps_ids_and_never_discloses_older_messages_to_a_new_recipient()
            }
        }
    }
    mod runtime {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn a_full_peer_queue_retries_the_current_contact_and_stops_after_disconnect() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::runtime::tests::a_full_peer_queue_retries_the_current_contact_and_stops_after_disconnect()
            }
            #[tokio::test]
            async fn cancelled_candidate_preserves_live_link_and_old_events_are_rejected()
            -> anyhow::Result<()> {
                install_fixture_host();
                campfire_networking::fixture_cases::room::runtime::tests::cancelled_candidate_preserves_live_link_and_old_events_are_rejected().await
            }
            #[test]
            fn crossed_dials_choose_the_same_connection_at_both_ends() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::runtime::tests::crossed_dials_choose_the_same_connection_at_both_ends()
            }
        }
    }
    mod stream_viewers {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn viewer_lists_follow_each_publisher_and_clear_on_unwatch_disconnect_and_stop() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::stream_viewers::tests::viewer_lists_follow_each_publisher_and_clear_on_unwatch_disconnect_and_stop()
            }
        }
    }
    mod tests {
        use super::install_fixture_host;
        #[test]
        fn real_quic_delivers_one_message_with_all_files_and_downloads_each_snapshot() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::real_quic_delivers_one_message_with_all_files_and_downloads_each_snapshot()
        }
        #[test]
        fn outgoing_media_continues_while_chat_history_write_and_room_events_are_blocked() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::outgoing_media_continues_while_chat_history_write_and_room_events_are_blocked()
        }
        #[test]
        fn real_quic_deleting_a_message_stops_new_downloads_without_leaving_the_room() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::real_quic_deleting_a_message_stops_new_downloads_without_leaving_the_room()
        }
        #[test]
        fn real_quic_reactions_bind_actor_to_connection_and_remain_idempotent() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::real_quic_reactions_bind_actor_to_connection_and_remain_idempotent()
        }
        #[test]
        fn real_quic_text_and_asynchronous_file_preparation_keep_the_selected_channel() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::real_quic_text_and_asynchronous_file_preparation_keep_the_selected_channel()
        }
        #[test]
        fn message_changes_bind_the_author_to_the_connection_and_deliver_edits_and_deletion() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::message_changes_bind_the_author_to_the_connection_and_deliver_edits_and_deletion()
        }
        #[test]
        fn selected_room_call_rings_only_chosen_peers_and_an_empty_selection_never_broadcasts() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::selected_room_call_rings_only_chosen_peers_and_an_empty_selection_never_broadcasts()
        }
        #[test]
        fn local_network_room_requires_admission_and_delivers_chat_and_voice_by_ip() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::local_network_room_requires_admission_and_delivers_chat_and_voice_by_ip()
        }
        #[test]
        fn live_room_nickname_updates_the_authenticated_member_and_new_messages() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::live_room_nickname_updates_the_authenticated_member_and_new_messages()
        }
        #[test]
        fn room_display_names_bound_unicode_and_ignore_control_characters() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::room_display_names_bound_unicode_and_ignore_control_characters()
        }
        #[test]
        fn readable_member_address_preserves_room_wire_format() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::readable_member_address_preserves_room_wire_format()
        }
        #[test]
        fn sticker_reaches_a_second_peer_without_installing_the_pack() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::sticker_reaches_a_second_peer_without_installing_the_pack()
        }
        #[test]
        fn oversized_message_does_not_disconnect_room() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::oversized_message_does_not_disconnect_room()
        }
        #[test]
        fn a_reply_keeps_the_original_author_and_message_id_across_local_peers() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::a_reply_keeps_the_original_author_and_message_id_across_local_peers()
        }
        #[tokio::test]
        async fn discarded_link_does_not_emit_room_events() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::discarded_link_does_not_emit_room_events().await
        }
        #[test]
        fn concurrent_guest_with_same_key_uses_one_roster_entry() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::concurrent_guest_with_same_key_uses_one_roster_entry()
        }
        #[test]
        fn room_friend_requests_presence_and_ringing() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::room_friend_requests_presence_and_ringing()
        }
        #[test]
        fn room_identity_persists_across_rejoins_and_is_independent_of_nickname() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::room_identity_persists_across_rejoins_and_is_independent_of_nickname()
        }
        #[test]
        fn eleven_peers_form_mesh_and_exchange_messages() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::eleven_peers_form_mesh_and_exchange_messages()
        }
        #[test]
        #[ignore = "Explicit 20-node loopback stress; no media devices or Internet"]
        fn twenty_peers_form_mesh_and_exchange_messages() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::twenty_peers_form_mesh_and_exchange_messages()
        }
        #[test]
        fn room_can_shut_down_when_the_command_queue_has_no_capacity() -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::room_can_shut_down_when_the_command_queue_has_no_capacity()
        }
        #[test]
        fn a_shared_udp_port_does_not_accept_an_invitation_for_a_different_room()
        -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::a_shared_udp_port_does_not_accept_an_invitation_for_a_different_room()
        }
        #[test]
        #[ignore = "Explicit 50-node loopback stress; no media devices or Internet"]
        fn fifty_peers_form_mesh_and_exchange_messages() {
            install_fixture_host();
            campfire_networking::fixture_cases::room::tests::fifty_peers_form_mesh_and_exchange_messages()
        }
    }
    mod voice {
        use super::install_fixture_host;
        mod tests {
            use super::install_fixture_host;
            #[test]
            fn presence_retains_its_legacy_voice_fields_and_normalizes_detached_routes() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::presence_retains_its_legacy_voice_fields_and_normalizes_detached_routes()
            }
            #[test]
            fn real_quic_keeps_voice_channels_separate_and_moves_a_speaker_without_old_capture_frames()
             {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::real_quic_keeps_voice_channels_separate_and_moves_a_speaker_without_old_capture_frames()
            }
            #[test]
            fn a_microphone_sender_keeps_its_capture_epoch_after_a_channel_move() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::a_microphone_sender_keeps_its_capture_epoch_after_a_channel_move()
            }
            #[test]
            fn returning_to_a_channel_discards_its_old_listener_queue_without_blocking_the_gui() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::returning_to_a_channel_discards_its_old_listener_queue_without_blocking_the_gui()
            }
            #[test]
            fn replacing_or_stopping_a_connection_invalidates_already_received_frames() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::replacing_or_stopping_a_connection_invalidates_already_received_frames()
            }
            #[test]
            fn voice_envelopes_reject_legacy_frames_unknown_channels_and_wrong_routes() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::voice_envelopes_reject_legacy_frames_unknown_channels_and_wrong_routes()
            }
            #[test]
            fn subscribed_voice_bypasses_an_unpolled_event_queue_and_returns_to_polling_on_drop() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::subscribed_voice_bypasses_an_unpolled_event_queue_and_returns_to_polling_on_drop()
            }
            #[test]
            fn replacing_a_voice_subscription_survives_the_previous_lease_being_dropped() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::replacing_a_voice_subscription_survives_the_previous_lease_being_dropped()
            }
            #[test]
            fn subscribed_playback_rechecks_listener_epochs_and_peer_lifetime() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::subscribed_playback_rechecks_listener_epochs_and_peer_lifetime()
            }
            #[test]
            fn leaving_voice_waits_for_an_in_progress_inbox_enqueue_before_playback_is_cleared() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::leaving_voice_waits_for_an_in_progress_inbox_enqueue_before_playback_is_cleared()
            }
            #[test]
            fn detaching_output_waits_until_its_last_in_progress_delivery_finishes() {
                install_fixture_host();
                campfire_networking::fixture_cases::room::voice::tests::detaching_output_waits_until_its_last_in_progress_delivery_finishes()
            }
        }
    }
}
mod router_mapping {
    use super::install_fixture_host;
    #[tokio::test]
    async fn selects_another_wan_service_after_an_empty_external_address() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::router_mapping::selects_another_wan_service_after_an_empty_external_address().await
    }
    #[test]
    fn rejects_shared_private_and_special_router_addresses() {
        install_fixture_host();
        campfire_networking::fixture_cases::router_mapping::rejects_shared_private_and_special_router_addresses()
    }
    #[cfg(all(test, any(windows, target_os = "linux")))]
    #[tokio::test]
    #[ignore = "Queries the physical router over UPnP without creating any mappings"]
    async fn selected_physical_adapter_discovers_upnp_gateway() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::router_mapping::selected_physical_adapter_discovers_upnp_gateway().await
    }
    #[cfg(all(test, any(windows, target_os = "linux")))]
    #[tokio::test]
    #[ignore = "Creates and removes a temporary mapping for an isolated UDP socket on the physical router"]
    async fn physical_router_reuses_a_temporary_port_after_release() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::router_mapping::physical_router_reuses_a_temporary_port_after_release().await
    }
    #[tokio::test]
    async fn requests_a_temporary_udp_lease_and_releases_the_granted_port() {
        install_fixture_host();
        campfire_networking::fixture_cases::router_mapping::requests_a_temporary_udp_lease_and_releases_the_granted_port().await
    }
}
mod session {
    use super::install_fixture_host;
    mod tests {
        use super::install_fixture_host;
        #[test]
        fn automatic_admission_waits_for_command_capacity() {
            install_fixture_host();
            campfire_networking::fixture_cases::session::tests::automatic_admission_waits_for_command_capacity()
        }
    }
}
#[cfg(windows)]
mod udp_source_retry_tests {
    use super::install_fixture_host;
    #[cfg(all(test, windows))]
    #[test]
    fn one_retry_keeps_the_datagram_and_propagates_the_second_result() {
        install_fixture_host();
        campfire_networking::fixture_cases::udp_source_retry_tests::one_retry_keeps_the_datagram_and_propagates_the_second_result()
    }
    #[cfg(all(test, windows))]
    #[test]
    fn no_retry_after_a_success_or_an_ineligible_failure() {
        install_fixture_host();
        campfire_networking::fixture_cases::udp_source_retry_tests::no_retry_after_a_success_or_an_ineligible_failure()
    }
    #[cfg(all(test, windows))]
    #[test]
    fn no_retry_when_the_route_lookup_fails_or_selects_another_address() {
        install_fixture_host();
        campfire_networking::fixture_cases::udp_source_retry_tests::no_retry_when_the_route_lookup_fails_or_selects_another_address()
    }
    #[cfg(all(test, windows))]
    #[test]
    fn native_loopback_retry_preserves_source_ip_and_port() -> std::io::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::udp_source_retry_tests::native_loopback_retry_preserves_source_ip_and_port()
    }
    #[cfg(all(test, windows))]
    #[test]
    #[ignore = "Requires a local non-loopback IPv4 address in CAMPFIRE_N03_FIXTURE_IFACE_IPV4"]
    fn native_retry_preserves_each_of_two_local_interface_routes() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::udp_source_retry_tests::native_retry_preserves_each_of_two_local_interface_routes()
    }
}
mod voice_timing_fixture {
    use super::install_fixture_host;
    #[test]
    fn timing_export_replaces_session_ids_and_reports_incomplete_traces() {
        install_fixture_host();
        campfire_networking::fixture_cases::voice_timing_fixture::timing_export_replaces_session_ids_and_reports_incomplete_traces()
    }
    #[test]
    fn busy_or_full_trace_does_not_block_audio_and_reports_its_own_losses() {
        install_fixture_host();
        campfire_networking::fixture_cases::voice_timing_fixture::busy_or_full_trace_does_not_block_audio_and_reports_its_own_losses()
    }
    mod transport {
        use super::install_fixture_host;
        #[test]
        fn transport_export_preserves_route_ordinals_and_reports_dropped_samples() {
            install_fixture_host();
            campfire_networking::fixture_cases::voice_timing_fixture::transport::transport_export_preserves_route_ordinals_and_reports_dropped_samples()
        }
    }
}
mod vpn_bypass {
    use super::install_fixture_host;
    #[cfg(all(test, windows))]
    #[test]
    fn old_settings_keep_vpn_bypass_enabled_but_require_manual_choice() -> anyhow::Result<()> {
        install_fixture_host();
        for key in ["bypass_happ", "bypass_happ_over_wifi"] {
            let settings: crate::profile_settings::Settings =
                serde_json::from_value(serde_json::json!({(key): true}))?;
            let saved = serde_json::to_value(settings)?;
            assert_eq!(saved["bypass_vpn"], true);
            assert!(saved["vpn_adapter"].is_null());
        }
        campfire_networking::fixture_cases::vpn_bypass::old_settings_keep_vpn_bypass_enabled_but_require_manual_choice()
    }
    #[cfg(all(test, any(windows, target_os = "linux")))]
    #[tokio::test]
    #[ignore = "Sets a process-wide invalid physical adapter policy; run this test alone"]
    async fn unavailable_physical_adapter_blocks_direct_quic() -> anyhow::Result<()> {
        install_fixture_host();
        campfire_networking::fixture_cases::vpn_bypass::unavailable_physical_adapter_blocks_direct_quic().await
    }
    mod linux {
        use super::install_fixture_host;
        #[cfg(target_os = "linux")]
        #[test]
        #[ignore = "Sets a process-wide loopback restriction for the socket test; run this test alone"]
        fn linux_quic_and_upnp_sockets_are_bound_in_the_kernel() -> anyhow::Result<()> {
            install_fixture_host();
            campfire_networking::fixture_cases::vpn_bypass::linux::linux_quic_and_upnp_sockets_are_bound_in_the_kernel()
        }
    }
}
