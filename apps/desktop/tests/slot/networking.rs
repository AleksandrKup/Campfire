//! Network cases registered in the permanent desktop test slot.

macro_rules! network_cases {
    (async $module:tt; $($(#[$attribute:meta])* $case:ident $(-> $result:ty)?,)+) => {
        $(
            #[tokio::test]
            $(#[$attribute])*
            async fn $case() $(-> $result)? {
                crate::storage::install_fixture_host();
                network_cases!(@fixture $module, $case)().await
            }
        )+
    };
    ($module:tt; $($(#[$attribute:meta])* $case:ident $(-> $result:ty)?,)+) => {
        $(
            #[test]
            $(#[$attribute])*
            fn $case() $(-> $result)? {
                crate::storage::install_fixture_host();
                network_cases!(@fixture $module, $case)()
            }
        )+
    };
    (@fixture ($($module:ident)::+), $case:ident) => {
        campfire_networking::fixture_cases::$($module)::+::$case
    };
}

mod binding {
    network_cases!(async (binding);
        #[cfg(all(test, windows))]
        #[ignore = "Requires a connected physical adapter for the direct QUIC check"]
        selected_physical_adapter_carries_direct_quic -> anyhow::Result<()>,
    );
    mod tests {
        network_cases!(async (binding::tests);
            both_profile_services_accept_the_saved_address_after_rebinding_the_same_key -> anyhow::Result<()>,
            occupied_ports_and_unreadable_or_future_configuration_never_silently_change_address -> anyhow::Result<()>,
        );
    }
}
mod connection_status {
    mod loss {
        mod tests {
            network_cases!((connection_status::loss::tests);
                traffic_window_expires_old_loss_and_idle_is_not_zero_percent,
                sparse_traffic_counter_resets_and_delayed_loss_never_produce_invalid_rates,
            );
        }
    }
    mod tests {
        network_cases!(async (connection_status::tests);
            real_loopback_traffic_populates_transport_statistics -> anyhow::Result<()>,
        );
        network_cases!((connection_status::tests);
            replacing_connection_or_selected_path_discards_old_loss_samples,
        );
    }
}
mod contacts {
    mod direct_messages {
        mod tests {
            network_cases!(async (contacts::direct_messages::tests);
                direct_delivery_requires_the_matching_receipt_and_a_durable_confirmation -> anyhow::Result<()>,
            );
            network_cases!((contacts::direct_messages::tests);
                offline_direct_text_stays_pending_and_confirms_on_retry_with_the_same_id -> anyhow::Result<()>,
                only_the_friend_can_send_and_duplicate_wire_messages_keep_one_record -> anyhow::Result<()>,
            );
        }
    }
    mod local_network_tests {
        network_cases!((contacts::local_network_tests);
            direct_contact_service_authenticates_presence_and_calls_without_external_services -> anyhow::Result<()>,
            saved_friend_address_authenticates_after_contact_service_restart -> anyhow::Result<()>,
        );
    }
    mod presence {
        mod tests {
            network_cases!((contacts::presence::tests);
                a_delayed_incoming_ping_cannot_restore_online_after_a_confirmed_invisible_status,
            );
        }
    }
    mod protocol {
        mod mutation_tests {
            network_cases!(async (contacts::protocol::mutation_tests);
                contact_frame_mutations_keep_json_and_size_boundaries,
                #[ignore = "Explicit 100000-case contact parser campaign; no connections"]
                extended_contact_parser_mutation_campaign,
            );
        }
    }
    mod tests {
        network_cases!((contacts::tests);
            shared_udp_port_keeps_contacts_available_before_during_and_after_a_room -> anyhow::Result<()>,
            call_metadata_preserves_legacy_contact_messages,
            readable_address_name_preserves_contact_wire_format,
            removing_a_friend_revokes_the_saved_token_and_stops_presence_updates,
            friends_presence_is_authenticated_and_survives_outside_rooms,
        );
    }
}
mod errors {
    mod tests {
        network_cases!(async (errors::tests);
            incompatible_version_is_reported_for_room_join_and_friend_call,
            causes_survive_context_and_remote_reasons_are_not_shown,
            transport_errors_distinguish_refusal_missing_routes_and_self_connection,
        );
    }
}
mod event_queue {
    mod tests {
        network_cases!((event_queue::tests);
            applies_backpressure_and_can_shut_down_with_a_full_queue,
        );
    }
}
mod files {
    mod batch {
        mod tests {
            network_cases!(async (files::batch::tests);
                a_failed_batch_keeps_sources_and_existing_offers_and_removes_new_snapshots,
            );
        }
    }
    mod progress {
        mod tests {
            network_cases!((files::progress::tests);
                cancellation_cannot_report_a_committed_file_as_cancelled,
            );
        }
    }
    mod published {
        mod scope_tests {
            network_cases!(async (files::published::scope_tests);
                restores_only_the_rooms_own_published_attachments,
            );
        }
    }
    mod resume_tests {
        network_cases!(async (files::resume_tests);
            a_long_outgoing_snapshot_survives_restart_and_keeps_older_downloads_visible,
            restoring_outgoing_files_skips_an_oversized_descriptor_and_keeps_the_next_offer,
            long_unicode_names_fit_windows_and_previously_valid_names_stay_stable,
            interrupted_transfer_resumes_a_saved_prefix_and_excludes_it_from_transfer_speed,
            zero_offset_starts_a_new_file_and_missing_offset_preserves_a_saved_prefix,
            receiving_a_long_unicode_filename_publishes_and_keeps_an_existing_copy,
            corrupt_prefix_is_discarded_and_invalid_offsets_preserve_the_existing_partial,
            concurrent_downloads_and_final_file_races_never_overwrite_completed_data,
            explicit_cancellation_discards_a_preexisting_prefix_and_does_not_create_a_final_file,
            real_quic_sender_resumes_an_interruption_and_accepts_an_explicit_zero_offset -> anyhow::Result<()>,
            cancelling_one_upload_does_not_interrupt_another_recipient -> anyhow::Result<()>,
        );
    }
    mod tests {
        network_cases!((files::tests);
            local_outgoing_preview_lookup_keeps_received_and_outgoing_separate_and_rejects_traversal,
        );
        network_cases!(async (files::tests);
            offline_integrity_check_detects_same_size_corruption_without_changing_files,
            cancellation_waits_for_in_flight_file_creation_before_cleanup,
            cancellation_interrupts_a_stalled_partial_file_and_removes_it,
            verified_download_reports_actual_bytes_and_keeps_an_existing_copy,
            corrupt_payload_never_becomes_a_downloaded_file,
        );
        network_cases!((files::tests);
            downloaded_attachment_is_found_after_restart,
        );
        network_cases!(async (files::tests);
            failed_snapshot_leaves_no_attachment_directory,
        );
        network_cases!((files::tests);
            hostile_names_stay_in_download_directory,
        );
    }
    mod transfer {
        mod request_tests {
            network_cases!((files::transfer::request_tests);
                cancelled_partial_open_keeps_the_cancelled_progress_state,
            );
            network_cases!(async (files::transfer::request_tests);
                only_exact_eight_byte_offsets_are_accepted,
            );
        }
    }
}
mod framing {
    mod tests {
        network_cases!(async (framing::tests);
            oversized_prefix_is_rejected_before_reading_an_absent_body,
        );
    }
}
mod load_profile {
    network_cases!((load_profile);
        #[ignore = "Explicit 11-node loopback CPU/RAM/traffic profile; no capture or microphone"]
        profile_eleven_peer_mesh -> anyhow::Result<()>,
        #[ignore = "Explicit 20-node loopback CPU/RAM/traffic profile; no capture or microphone"]
        profile_twenty_peer_mesh -> anyhow::Result<()>,
        #[ignore = "Explicit 50-node loopback CPU/RAM/traffic profile; no capture or microphone"]
        profile_fifty_peer_mesh -> anyhow::Result<()>,
        retaining_only_metric_counters_keeps_closed_endpoint_totals_and_exports_no_identity,
    );
}
mod mode {
    mod tests {
        network_cases!(async (mode::tests);
            direct_mode_has_no_external_lookup_or_relay_and_can_connect_by_ip -> anyhow::Result<()>,
        );
    }
}
mod network_resume {
    network_cases!((network_resume);
        #[cfg(windows)]
        #[ignore = "Isolated repeated native power-notification registration; no actual suspend"]
        repeated_resume_subscriptions_release_native_handles -> anyhow::Result<()>,
    );
    mod tests {
        network_cases!((network_resume::tests);
            resume_coalesces_notifications_and_retries_only_the_full_service_queue -> anyhow::Result<()>,
        );
    }
}
mod process_resources {
    network_cases!((process_resources);
        current_process_sampling_preserves_the_transport_report_contract,
        current_process_thread_sampling_returns_a_live_count,
    );
    #[cfg(windows)]
    mod handle_types {
        network_cases!((process_resources::handle_types);
            #[cfg(windows)]
            process_handle_categories_detect_owned_events_without_exporting_identifiers -> anyhow::Result<()>,
            #[cfg(windows)]
            #[ignore = "Explicit isolated stability check of the handle-category sampler"]
            repeated_snapshots_release_their_kernel_handles -> anyhow::Result<()>,
        );
    }
}
mod reconnect_fixture {
    mod tests {
        network_cases!((reconnect_fixture::tests);
            incoming_attempts_keep_unresolved_identity_private_and_redact_addresses,
            incoming_control_rejects_old_other_host_and_unrelated_failure_events,
            #[ignore = "Explicit loopback room/Iroh tracing; synthetic profiles, no public network or audio devices"]
            native_room_trace_observes_incoming_success_and_alpn_failure -> anyhow::Result<()>,
            simultaneous_dial_lifecycles_are_retained_below_the_event_limit,
            a_full_reconnect_report_stays_bounded_and_counts_omitted_events,
        );
    }
}
mod room {
    mod access {
        mod tests {
            network_cases!((room::access::tests);
                revocation_restore_and_generations_survive_reload_and_reject_older_decisions,
                access_decisions_bind_authority_room_member_state_generation_and_name,
                corrupted_or_future_access_files_are_never_replaced_and_close_proofs_are_small,
                real_quic_revocation_disconnects_the_key_rejects_its_old_permit_and_allows_a_newer_restoration,
                a_handshake_batch_never_persists_a_partial_or_conflicting_policy,
                profile_access_restore_keeps_newer_local_decisions_and_rejects_modified_records,
                startup_can_learn_a_newer_restoration_but_an_active_room_does_not_wait_on_revocation,
                an_unavailable_backup_path_cannot_split_live_and_persisted_access_policy,
                #[cfg(windows)]
                a_failed_authoritative_file_replacement_keeps_access_memory_and_disk_unchanged,
            );
        }
    }
    mod admission {
        mod delegation_tests {
            network_cases!((room::admission::delegation_tests);
                delegated_permit_binds_issuer_certificate_target_and_expiry_while_legacy_permits_still_work,
                revoking_an_organizer_invalidates_delegated_permits_without_marking_the_guest_revoked,
            );
            network_cases!(async (room::admission::delegation_tests);
                revocation_during_pending_approval_cannot_persist_or_issue_a_new_guest_permit,
            );
            network_cases!((room::admission::delegation_tests);
                removing_admission_power_keeps_the_organizer_membership_lease_but_access_revocation_does_not,
                private_calls_cannot_delegate_admission_or_use_a_public_room_delegated_permit,
            );
            network_cases!(async (room::admission::delegation_tests);
                accepting_a_valid_delegated_permit_does_not_reissue_or_launder_its_authority,
                organizer_approval_requires_confirmation_after_revocation_regrant_and_restart,
                renewal_in_the_same_epoch_preserves_saved_approval_after_restart,
            );
            network_cases!((room::admission::delegation_tests);
                legacy_approvals_belong_only_to_the_creator_and_unknown_formats_fail_closed,
            );
            network_cases!(async (room::admission::delegation_tests);
                revocation_and_regrant_while_approval_is_pending_requires_a_new_request,
                importing_another_organizer_identity_cannot_reuse_local_approvals_from_the_same_epoch,
            );
        }
        mod tests {
            network_cases!(async (room::admission::tests);
                an_invitation_expiring_while_approval_is_pending_does_not_save_access,
                membership_survives_reissue_but_respects_revocation_and_observer_identity,
            );
            network_cases!((room::admission::tests);
                permits_bind_host_room_member_version_signature_and_expiration,
            );
        }
    }
    mod admission_tests {
        network_cases!((room::admission_tests);
            automatic_invitation_waits_for_an_offline_participant_and_admits_without_owner,
            approval_is_required_for_a_new_key_and_survives_host_and_guest_restart,
            closing_before_approval_releases_the_request_for_the_same_key,
            signed_admission_forms_a_mesh_and_cannot_be_bypassed_via_a_neighbor,
        );
    }
    mod avatar_tests {
        network_cases!((room::avatar_tests);
            room_avatars_are_requested_by_digest_and_follow_the_authenticated_member,
        );
    }
    mod connections {
        mod tests {
            network_cases!(async (room::connections::tests);
                roster_uses_authenticated_observed_tuple_without_accumulating_hints -> anyhow::Result<()>,
            );
        }
        mod pending {
            mod tests {
                network_cases!(async (room::connections::pending::tests);
                    stale_completion_cannot_remove_a_replacement_and_acceptance_does_not_abort_setup,
                    leaving_the_room_cancels_every_unaccepted_worker,
                );
            }
        }
        mod transport {
            mod one_way_fixture {
                network_cases!(async (room::connections::transport::one_way_fixture);
                    #[ignore = "Controlled loss of only the listener's UDP replies on a fixed local QUIC path"]
                    classify_the_handshakes_when_only_the_return_direction_is_lost -> anyhow::Result<()>,
                );
            }
            mod tests {
                network_cases!(async (room::connections::transport::tests);
                    a_silent_transport_expires_and_a_fresh_attempt_remains_usable -> anyhow::Result<()>,
                );
            }
        }
    }
    mod delegations {
        mod tests {
            network_cases!((room::delegations::tests);
                admission_delegation_revocation_survives_restart_and_blocks_old_certificates,
                delegation_binds_every_permission_field_and_rejects_other_signers,
                delegation_batches_are_atomic_and_expired_certificates_never_grant_admission,
                renewing_admission_permissions_keeps_existing_permits_but_revocation_does_not,
                #[cfg(windows)]
                permission_commit_cannot_diverge_on_backup_or_authoritative_file_write_errors,
                real_quic_organizer_admits_a_new_key_after_creator_stops_and_preserves_chat_and_voice,
                real_quic_revoking_admission_power_invalidates_guest_permit_and_creator_can_reconfirm_it,
                restoring_older_delegations_cannot_restore_revoked_power_and_tampering_is_atomic,
                real_quic_pending_request_closes_when_the_organizer_loses_admission_power,
                real_quic_an_offline_assigned_organizer_learns_its_certificate_without_creator_or_old_permit,
            );
        }
    }
    mod discovery {
        mod tests {
            network_cases!((room::discovery::tests);
                reverse_dial_waits_for_the_preferred_direction_without_resetting_on_new_rosters,
                a_selected_direct_path_fits_even_when_the_advertised_list_is_full,
                a_network_change_retries_confirmed_routes_without_promoting_untrusted_hints_or_writing_data,
                contact_routes_refresh_known_keys_without_enrolling_other_friends,
                only_authenticated_routes_are_persisted_and_cache_cannot_cross_rooms_or_future_versions,
                retries_use_backoff_and_give_untried_candidates_a_turn_without_dialing_self,
                fresh_roster_routes_shorten_backoff_without_retrying_an_unchanged_address,
                fresh_roster_routes_take_precedence_in_a_full_saved_address_list,
                discovery_roster_fits_the_control_frame_with_fifty_active_voice_listeners,
                stale_and_oversized_caches_are_bounded_and_do_not_replace_future_data,
                large_confirmed_route_sets_are_saved_within_the_readable_file_budget,
            );
        }
    }
    mod discovery_tests {
        network_cases!((room::discovery_tests);
            rejected_renewals_do_not_announce_a_guest_or_interrupt_other_voice_links -> anyhow::Result<()>,
            returning_guest_keeps_valid_membership_when_the_creator_clock_is_ahead -> anyhow::Result<()>,
            first_join_waits_for_a_valid_grant_then_retries_without_restart -> anyhow::Result<()>,
            a_creator_with_a_new_port_recovers_an_admitted_member_on_their_saved_route,
            admitted_peers_recover_after_individual_and_simultaneous_restarts_without_the_creator,
            orphaned_room_connects_guests_discovered_through_a_common_member,
            lower_key_guest_can_dial_the_other_guest_while_both_see_the_creator,
            three_clients_recover_after_a_temporary_admission_refusal_without_restart,
            three_clients_retry_after_expired_admission_without_restart,
            a_new_guest_uses_the_creator_address_learned_through_a_common_member,
            creator_recovers_a_returning_guest_through_their_common_member,
            two_pairs_recover_after_a_wrong_room_handshake,
            reverse_connection_restores_the_guest_permit,
            former_members_rejoin_after_a_month_without_the_owner_or_a_fresh_link,
            surviving_mesh_recovers_one_dropped_edge_without_restarting_members,
            resume_notifications_keep_the_live_room_and_voice_route -> anyhow::Result<()>,
            a_resumed_creator_recovers_a_returning_member_without_changing_its_own_address,
            restarted_creator_reaches_an_admitted_peer_that_advertised_a_stale_address -> anyhow::Result<()>,
            #[ignore = "Compare the production guest dial with a listener-only guest during reverse recovery"]
            reverse_recovery_with_and_without_guest_dial,
        );
        network_cases!(async (room::discovery_tests);
            network_change_closes_stalled_handshakes_and_starts_a_fresh_attempt -> anyhow::Result<()>,
            #[cfg(windows)]
            #[ignore = "Verifies a supplied saved invitation against the user's running room through the selected LAN adapter"]
            saved_invitation_authenticates_room_using_only_its_public_route -> anyhow::Result<()>,
        );
        mod background_failures {
            network_cases!((room::discovery_tests::background_failures);
                an_offline_discovery_peer_does_not_report_room_failure_while_the_creator_is_connected,
            );
        }
        #[cfg(windows)]
        mod process_restart {
            network_cases!((room::discovery_tests::process_restart);
                #[cfg(windows)]
                #[ignore = "Windows isolated process restart, chat/file/voice over local QUIC; no audio devices"]
                native_process_restart_keeps_identity_and_recovers_chat_files_and_voice -> anyhow::Result<()>,
                #[cfg(windows)]
                #[ignore = "Internal room process helper; invoke the parent restart test"]
                room_process_child -> anyhow::Result<()>,
            );
        }
        mod rebind_control {
            network_cases!(async (room::discovery_tests::rebind_control);
                #[ignore = "Native direct-only QUIC restart/rebind A/B; synthetic peers, no room admission"]
                saved_and_current_routes_after_network_change -> anyhow::Result<()>,
                #[ignore = "Isolated fresh native endpoint pairs with and without host network notification"]
                fresh_pairs_compare_network_change_after_guest_rebind -> anyhow::Result<()>,
                #[ignore = "Calibrate transport counters on two synthetic endpoints and a local silent UDP socket"]
                silent_route_distinguishes_outgoing_bytes_from_listener_activity -> anyhow::Result<()>,
            );
        }
        mod return_destinations {
            network_cases!((room::discovery_tests::return_destinations);
                obsolete_destination_counts_only_the_bound_guests_datagrams,
            );
        }
        mod return_transmits {
            network_cases!((room::discovery_tests::return_transmits);
                reads_direct_paths_with_and_without_a_requested_source,
                #[cfg(windows)]
                windows_udp_send_can_report_success_after_a_socket_error -> anyhow::Result<()>,
            );
            mod send_errors {
                network_cases!((room::discovery_tests::return_transmits::send_errors);
                    classifies_the_failed_transmit_independently_of_success_events,
                );
            }
        }
        mod reverse_tuple {
            network_cases!((room::discovery_tests::reverse_tuple);
                #[ignore = "Inspect the incoming QUIC tuple and compare ordinary UDP on its exact ports after room closure"]
                listener_handshake_and_post_close_udp,
            );
        }
        mod strict_udp {
            network_cases!((room::discovery_tests::strict_udp);
                #[cfg(windows)]
                distinguishes_native_rejection_from_delivery_for_both_source_modes -> std::io::Result<()>,
                counts_distinct_returned_segments_and_checks_their_source -> std::io::Result<()>,
                bounds_replay_without_changing_original_segmentation,
            );
        }
    }
    mod event_bridge {
        mod tests {
            network_cases!((room::event_bridge::tests);
                room_messages_are_saved_before_delivery_and_replays_do_not_duplicate_history,
            );
        }
    }
    mod invitation_tests {
        network_cases!((room::invitation_tests);
            expiration_blocks_new_keys_renewal_reaches_peers_and_approved_keys_can_return,
        );
    }
    mod invitations {
        mod tests {
            network_cases!((room::invitations::tests);
                invitation_deadline_is_signed_and_renewal_keeps_the_room_identity,
            );
        }
    }
    mod load_tests {
        mod resource_soak {
            network_cases!((room::load_tests::resource_soak);
                #[ignore = "Explicit repeated loopback sessions and current-process resource sampling; no real devices"]
                repeated_sessions_release_transport_resources -> anyhow::Result<()>,
            );
        }
    }
    mod pins {
        mod tests {
            network_cases!((room::pins::tests);
                removal_survives_restart_and_rejects_a_replayed_pin,
                signature_covers_room_author_message_state_generation_and_creator,
                corrupt_or_newer_pin_files_stop_loading_without_overwriting_data,
                real_quic_shares_pins_with_late_joiners_and_rejects_changes_from_a_guest,
                an_invalid_or_conflicting_batch_cannot_persist_its_valid_prefix,
                #[cfg(windows)]
                shared_pin_commit_has_one_authoritative_file_and_failed_replacement_keeps_state,
            );
        }
    }
    mod private_calls {
        mod tests {
            network_cases!((room::private_calls::tests);
                private_call_members_are_signed_and_do_not_change_shared_room_identifiers,
                real_quic_private_call_admits_invited_keys_and_rejects_an_outsider_at_both_neighbors,
            );
        }
    }
    mod protocol {
        mod mutation_tests {
            network_cases!((room::protocol::mutation_tests);
                invitations_require_direct_routes_for_the_host_and_any_other_entry_point -> anyhow::Result<()>,
            );
            network_cases!(async (room::protocol::mutation_tests);
                room_frame_and_signed_invitation_mutations_keep_parser_invariants,
                #[ignore = "Explicit 100000-case room/invitation campaign; no connections"]
                extended_room_parser_mutation_campaign,
            );
        }
        mod prefix_tests {
            network_cases!((room::protocol::prefix_tests);
                the_stable_prefix_preserves_the_signed_room_and_validates_the_envelope,
            );
        }
    }
    mod recent_messages {
        mod tests {
            network_cases!((room::recent_messages::tests);
                replay_uses_the_latest_revision_and_a_deleted_message_never_restores_its_body,
                replay_is_bounded_keeps_ids_and_never_discloses_older_messages_to_a_new_recipient,
            );
        }
    }
    mod runtime {
        mod tests {
            network_cases!(async (room::runtime::tests);
                orphaned_common_member_announces_despite_a_lower_connected_key -> anyhow::Result<()>,
            );
            network_cases!((room::runtime::tests);
                a_full_peer_queue_retries_the_current_contact_and_stops_after_disconnect,
                a_full_peer_queue_retries_the_latest_own_address_without_stale_metadata,
            );
            network_cases!(async (room::runtime::tests);
                cancelled_candidate_preserves_live_link_and_old_events_are_rejected -> anyhow::Result<()>,
            );
            network_cases!((room::runtime::tests);
                crossed_dials_choose_the_same_connection_at_both_ends,
            );
        }
    }
    mod stream_viewers {
        mod tests {
            network_cases!((room::stream_viewers::tests);
                viewer_lists_follow_each_publisher_and_clear_on_unwatch_disconnect_and_stop,
                hevc_uses_capabilities_of_every_current_viewer,
            );
        }
    }
    mod tests {
        network_cases!((room::tests);
            real_quic_delivers_one_message_with_all_files_and_downloads_each_snapshot,
            chat_pressure_never_blocks_watch_or_voice_route_and_then_drains_in_order,
            outgoing_media_continues_while_chat_history_write_and_room_events_are_blocked,
            real_quic_deleting_a_message_stops_new_downloads_without_leaving_the_room,
            real_quic_reactions_bind_actor_to_connection_and_remain_idempotent,
            real_quic_text_and_asynchronous_file_preparation_keep_the_selected_channel,
            message_changes_bind_the_author_to_the_connection_and_deliver_edits_and_deletion,
            selected_room_call_rings_only_chosen_peers_and_an_empty_selection_never_broadcasts,
            local_network_room_requires_admission_and_delivers_chat_and_voice_by_ip,
            live_room_nickname_updates_the_authenticated_member_and_new_messages,
            room_display_names_bound_unicode_and_ignore_control_characters,
            readable_member_address_preserves_room_wire_format,
            sticker_reaches_a_second_peer_without_installing_the_pack,
            oversized_message_does_not_disconnect_room,
            a_reply_keeps_the_original_author_and_message_id_across_local_peers,
        );
        network_cases!(async (room::tests);
            discarded_link_does_not_emit_room_events,
        );
        network_cases!((room::tests);
            concurrent_guest_with_same_key_uses_one_roster_entry,
            room_friend_requests_presence_and_ringing,
            room_identity_persists_across_rejoins_and_is_independent_of_nickname,
            eleven_peers_form_mesh_and_exchange_messages,
            #[ignore = "Explicit 20-node loopback stress; no media devices or Internet"]
            twenty_peers_form_mesh_and_exchange_messages,
            room_can_shut_down_when_the_command_queue_has_no_capacity -> anyhow::Result<()>,
            a_shared_udp_port_does_not_accept_an_invitation_for_a_different_room -> anyhow::Result<()>,
            #[ignore = "Explicit 50-node loopback stress; no media devices or Internet"]
            fifty_peers_form_mesh_and_exchange_messages,
        );
    }
    mod voice {
        mod tests {
            network_cases!((room::voice::tests);
                presence_retains_its_legacy_voice_fields_and_normalizes_detached_routes,
                real_quic_keeps_voice_channels_separate_and_moves_a_speaker_without_old_capture_frames,
                a_microphone_sender_keeps_its_capture_epoch_after_a_channel_move,
                a_stalled_voice_sender_keeps_recent_speech_and_discards_expired_frames,
                an_empty_voice_queue_wakes_and_closes_without_losing_the_last_frame,
                returning_to_a_channel_discards_its_old_listener_queue_without_blocking_the_gui,
                replacing_or_stopping_a_connection_invalidates_already_received_frames,
                voice_envelopes_reject_legacy_frames_unknown_channels_and_wrong_routes,
                subscribed_voice_bypasses_an_unpolled_event_queue_and_returns_to_polling_on_drop,
                replacing_a_voice_subscription_survives_the_previous_lease_being_dropped,
                subscribed_playback_rechecks_listener_epochs_and_peer_lifetime,
                leaving_voice_waits_for_an_in_progress_inbox_enqueue_before_playback_is_cleared,
                detaching_output_waits_until_its_last_in_progress_delivery_finishes,
            );
        }
    }
}
mod router_mapping {
    network_cases!(async (router_mapping);
        temporary_mapping_retries_discovery_and_renewal_without_duplicates,
        unsupported_lookup_and_lost_allocation_do_not_create_extra_leases_after_restart,
        expired_mapping_is_withdrawn_and_shutdown_cancels_read_only_requests,
    );
    network_cases!(async (router_mapping);
        selects_another_wan_service_after_an_empty_external_address -> anyhow::Result<()>,
    );
    network_cases!((router_mapping);
        rejects_shared_private_and_special_router_addresses,
    );
    network_cases!(async (router_mapping);
        #[cfg(all(test, any(windows, target_os = "linux")))]
        #[ignore = "Queries the physical router over UPnP without creating any mappings"]
        selected_physical_adapter_discovers_upnp_gateway -> anyhow::Result<()>,
        #[cfg(all(test, any(windows, target_os = "linux")))]
        #[ignore = "Creates and removes a temporary mapping for an isolated UDP socket on the physical router"]
        physical_router_reuses_a_temporary_port_after_release -> anyhow::Result<()>,
        requests_a_temporary_udp_lease_and_releases_the_granted_port,
    );
}
mod session {
    mod tests {
        network_cases!((session::tests);
            automatic_admission_waits_for_command_capacity,
        );
    }
}
#[cfg(windows)]
mod udp_source_retry_tests {
    network_cases!((udp_source_retry_tests);
        #[cfg(all(test, windows))]
        one_retry_keeps_the_datagram_and_propagates_the_second_result,
        #[cfg(all(test, windows))]
        no_retry_after_a_success_or_an_ineligible_failure,
        #[cfg(all(test, windows))]
        no_retry_when_the_route_lookup_fails_or_selects_another_address,
        #[cfg(all(test, windows))]
        native_loopback_retry_preserves_source_ip_and_port -> std::io::Result<()>,
        #[cfg(all(test, windows))]
        #[ignore = "Requires a local non-loopback IPv4 address in CAMPFIRE_N03_FIXTURE_IFACE_IPV4"]
        native_retry_preserves_each_of_two_local_interface_routes -> anyhow::Result<()>,
    );
}
mod voice_timing_fixture {
    network_cases!((voice_timing_fixture);
        timing_export_replaces_session_ids_and_reports_incomplete_traces,
        busy_or_full_trace_does_not_block_audio_and_reports_its_own_losses,
    );
    mod transport {
        network_cases!((voice_timing_fixture::transport);
            transport_export_preserves_route_ordinals_and_reports_dropped_samples,
        );
    }
}
mod vpn_bypass {
    #[cfg(all(test, windows))]
    #[test]
    fn old_settings_keep_vpn_bypass_enabled_but_require_manual_choice() -> anyhow::Result<()> {
        crate::storage::install_fixture_host();
        for key in ["bypass_happ", "bypass_happ_over_wifi"] {
            let settings: crate::profile_settings::Settings =
                serde_json::from_value(serde_json::json!({(key): true}))?;
            let saved = serde_json::to_value(settings)?;
            assert_eq!(saved["bypass_vpn"], true);
            assert!(saved["vpn_adapter"].is_null());
        }
        campfire_networking::fixture_cases::vpn_bypass::old_settings_keep_vpn_bypass_enabled_but_require_manual_choice()
    }
    network_cases!(async (vpn_bypass);
        #[cfg(all(test, any(windows, target_os = "linux")))]
        #[ignore = "Sets a process-wide invalid physical adapter policy; run this test alone"]
        unavailable_physical_adapter_blocks_direct_quic -> anyhow::Result<()>,
    );
    mod linux {
        network_cases!((vpn_bypass::linux);
            #[cfg(target_os = "linux")]
            #[ignore = "Sets a process-wide loopback restriction for the socket test; run this test alone"]
            linux_quic_and_upnp_sockets_are_bound_in_the_kernel -> anyhow::Result<()>,
        );
    }
}
