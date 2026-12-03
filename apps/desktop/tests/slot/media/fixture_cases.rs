// Slot registrations for the capture and codec cases in campfire-media.

macro_rules! slot_case {
    (unit, $case:ident $(, #[$attribute:meta])*) => {
        $(#[$attribute])*
        #[test]
        fn $case() {
            crate::media::install_fixture_host();
            campfire_media::test_support::$case()
        }
    };
    (result, $case:ident $(, #[$attribute:meta])*) => {
        $(#[$attribute])*
        #[test]
        fn $case() -> anyhow::Result<()> {
            crate::media::install_fixture_host();
            campfire_media::test_support::$case()
        }
    };
}

mod codec_workers {
    mod tests {
        slot_case!(
            unit,
            reuses_one_idle_worker_and_drops_its_codec_on_the_same_thread
        );

        slot_case!(
            unit,
            parked_codec_expires_even_while_the_next_view_waits_for_packets
        );

        slot_case!(
            unit,
            simultaneous_views_keep_only_one_idle_worker_and_release_each_codec
        );

        slot_case!(
            unit,
            panicking_job_releases_its_codec_and_does_not_poison_the_next_view
        );
    }
}

mod stream_statistics {
    mod tests {
        slot_case!(
            unit,
            stage_rates_separate_packet_arrival_decoding_and_distinct_draws
        );
    }
}

mod screen {
    mod tests {
        #[cfg(target_os = "linux")]
        #[tokio::test]
        #[ignore = "Requires a fixture-owned X11 display and capture source"]
        async fn linux_x11_capture_reaches_the_isolated_decoder() -> anyhow::Result<()> {
            crate::media::install_fixture_host();
            campfire_media::test_support::linux_x11_capture_reaches_the_isolated_decoder().await
        }

        #[tokio::test]
        async fn a_ready_source_waits_for_activation_and_can_still_be_cancelled() {
            crate::media::install_fixture_host();
            campfire_media::test_support::a_ready_source_waits_for_activation_and_can_still_be_cancelled().await
        }
    }

    mod quality {
        mod tests {
            slot_case!(
                unit,
                original_4k_and_explicit_resolution_limits_use_the_expected_dimensions
            );
        }
    }

    mod preview {
        mod tests {

            slot_case!(result, a_local_frame_is_resized_and_keeps_its_visible_color);
            slot_case!(result, repeated_local_previews_release_their_worker_after_success_and_cancellation, #[cfg(windows)], #[ignore = "Repeated WGC preview of a fixture-owned 4K window, checks child exit on success and cancellation"]);
        }
    }

    mod bitrate {
        mod tests {
            slot_case!(
                unit,
                configured_floor_is_shared_at_start_under_pressure_and_after_viewer_changes
            );

            slot_case!(
                unit,
                configured_floor_allows_recovery_and_preserves_the_manual_ceiling
            );

            slot_case!(
                unit,
                stable_audiences_recover_per_viewer_inside_the_shared_upload_budget
            );

            slot_case!(
                unit,
                a_brief_loss_recovers_only_the_bitrate_recently_sent_to_one_viewer
            );

            slot_case!(
                unit,
                loss_recovery_leaves_room_on_a_slower_path_and_stops_when_viewers_change
            );

            slot_case!(
                unit,
                busy_single_viewer_stream_preserves_motion_budget_until_writes_block
            );

            slot_case!(
                unit,
                delay_only_does_not_cap_video_far_below_observed_throughput
            );

            slot_case!(
                unit,
                a_clean_static_scene_ends_the_loss_episode_before_motion_returns
            );

            slot_case!(
                unit,
                loss_and_one_blocked_write_do_not_confirm_a_capacity_collapse
            );

            slot_case!(
                unit,
                persistent_loss_without_queue_pressure_does_not_collapse_static_scene_quality
            );

            slot_case!(
                unit,
                queue_pressure_can_still_reduce_a_stream_after_a_loss_only_backoff
            );

            slot_case!(result, manual_headroom_is_applied_to_a_running_hardware_4k_encoder, #[cfg(windows)], #[ignore = "Requires Windows hardware H.264 encoder and decoder; synthetic frames only"]);

            slot_case!(
                unit,
                manual_limit_reduces_from_the_actual_load_when_a_static_scene_is_congested
            );

            slot_case!(
                unit,
                manual_limit_reserves_measured_headroom_after_pressure_then_resumes_probing
            );

            slot_case!(
                unit,
                manual_limit_headroom_can_fit_a_path_below_the_reduction_floor
            );

            slot_case!(
                unit,
                an_idle_delivery_estimate_expires_without_stranding_the_encoder_target
            );

            slot_case!(
                unit,
                viewer_changes_apply_immediately_even_below_one_megabit_per_viewer
            );

            slot_case!(
                unit,
                automatic_rate_uses_demand_and_shares_the_budget_above_100_mbps
            );

            slot_case!(
                unit,
                automatic_rate_leaves_space_on_the_slowest_measured_path
            );

            slot_case!(
                result,
                leaving_viewers_restore_the_floor_on_a_fixed_rate_software_session
            );

            slot_case!(
                result,
                automatic_encoder_keeps_adapting_when_software_requires_a_new_session
            );

            slot_case!(unit, a_clear_path_ramps_up_to_the_configured_maximum);

            slot_case!(
                unit,
                delay_and_loss_reduce_video_before_recovery_on_a_clear_path
            );

            slot_case!(
                unit,
                high_latency_starts_cautiously_then_the_fast_path_recovers
            );

            slot_case!(unit, a_known_slow_path_sets_the_initial_video_budget);

            slot_case!(
                unit,
                resetting_samples_applies_new_high_latency_without_restarting_a_known_path
            );

            slot_case!(
                unit,
                write_pressure_must_be_consecutive_and_sample_gaps_break_the_streak
            );
        }

        mod fixture {
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "Explicit local UDP impairment fixture with synthetic voice and video"]
            async fn impaired_voice_video() -> anyhow::Result<()> {
                crate::media::install_fixture_host();
                campfire_media::test_support::impaired_voice_video().await
            }
        }
    }

    mod source_end_fixture {
        slot_case!(result, closing_a_shared_window_reports_the_source_end, #[cfg(windows)], #[ignore = "Requires Windows Graphics Capture and hardware encoding for a fixture-owned window"]);
    }
}

pub(crate) mod video {
    pub(crate) use campfire_media::video::EncodedVideoPacket;
    mod player {
        mod tests {
            slot_case!(
                unit,
                overflow_keeps_the_latest_valid_keyframe_and_following_frames
            );

            slot_case!(
                unit,
                decoder_recovery_requests_a_keyframe_before_the_queue_overflows
            );

            slot_case!(
                unit,
                lost_dependencies_require_a_valid_keyframe_even_if_queue_has_space_again
            );
        }

        mod playout {
            mod tests {
                slot_case!(
                    unit,
                    a_paint_just_before_the_deadline_does_not_cause_two_frames_to_collide
                );

                slot_case!(unit, bounded_bursts_keep_order_and_a_stalled_ui_catches_up);

                slot_case!(
                    unit,
                    discontinuities_and_repeated_timestamps_cannot_hold_a_frame_indefinitely
                );

                slot_case!(
                    unit,
                    a_forward_timestamp_jump_cannot_starve_the_display_queue
                );
            }
        }
    }

    mod tests {
        slot_case!(
            unit,
            video_packets_preserve_native_resolution_and_reject_bad_headers
        );

        slot_case!(unit, hardware_4k60_roundtrip_benchmark, #[ignore = "Requires a GPU with a hardware H.264 encoder"]);

        slot_case!(result, hardware_4k60_p2p_delivery, #[ignore = "Requires Windows GPU; streams actual 4K H.264 over two P2P nodes"]);

        slot_case!(result, hardware_4k60_p2p_recovers_after_receive_burst, #[ignore = "Requires Windows GPU; overloads a synthetic 4K P2P receiver and measures recovery"]);

        slot_case!(result, received_keyframe_preview_decodes_in_the_codec_worker, #[cfg(target_os = "linux")]);

        mod p2p {
            slot_case!(unit, pacer_skips_missed_intervals_after_an_encoder_stall);

            slot_case!(result, two_viewers_decode_without_polling_either_window, #[ignore = "One hardware 4K source, two real QUIC viewers and two isolated decoder processes"]);
        }
    }

    mod encoder_options {
        mod tests {
            slot_case!(
                unit,
                explicit_software_encoder_and_decoder_preserve_frames_without_gpu
            );

            slot_case!(result, linux_codec_worker_decodes_packets_without_stdout_interference, #[cfg(target_os = "linux")]);

            slot_case!(
                unit,
                old_profiles_keep_hardware_and_explicit_software_survives_reload
            );

            slot_case!(unit, software_4k60_packets_decode_at_native_resolution, #[ignore = "Explicit synthetic 4K software encode with real hardware decode; no capture"]);

            slot_case!(unit, local_graphics_adapters_are_reported_without_device_identifiers, #[ignore = "Explicit read-only DXGI enumeration; no screen or media devices"]);
        }
    }

    mod codec {
        mod tests {
            slot_case!(unit, maximum_sequence_does_not_overflow_decoder, #[cfg(windows)]);

            slot_case!(unit, decoder_reuse_requires_identical_complete_h264_parameter_sets, #[cfg(windows)]);

            slot_case!(result, media_foundation_workers_reuse_compatible_4k_streams, #[cfg(windows)], #[ignore = "Requires Windows hardware Media Foundation H.264 encode and native D3D11 decode"]);

            slot_case!(result, sharing_reuses_a_texture_encoder_only_on_the_original_d3d11_device, #[cfg(windows)], #[ignore = "Requires native Media Foundation H.264 and distinct D3D11 devices"]);

            slot_case!(result, expired_media_foundation_codecs_do_not_accumulate_process_handles, #[cfg(windows)], #[ignore = "Explicit five-minute Media Foundation expiry resource probe; synthetic 4K, no capture"]);

            mod isolated_process {
                slot_case!(result, isolated_codecs_exchange_4k_textures, #[cfg(windows)], #[ignore = "Two-process synthetic 4K D3D11 and hardware Media Foundation encode/decode"]);

                mod stream {
                    slot_case!(result, continuous_shared_textures_survive_worker_exit, #[cfg(windows)], #[ignore = "Continuous synthetic 4K NV12 across processes, including forced exit and real idle expiry"]);

                    slot_case!(result, repeated_stream_worker_idle_expiry_bounds_parent_handles, #[cfg(windows)], #[ignore = "Ten real idle expiries in one parent, followed by another complete 4K session"]);
                }
            }

            mod activation_probe {
                slot_case!(result, bare_media_foundation_encoder_activation_handle_counts, #[cfg(windows)], #[ignore = "requires a hardware H.264 Media Foundation encoder"]);

                slot_case!(result, release_media_foundation_between_encoder_activations, #[cfg(windows)], #[ignore = "requires a hardware H.264 Media Foundation encoder"]);

                slot_case!(result, release_com_and_media_foundation_between_encoder_activations, #[cfg(windows)], #[ignore = "requires a hardware H.264 Media Foundation encoder"]);

                slot_case!(result, release_worker_thread_between_encoder_activations, #[cfg(windows)], #[ignore = "requires a hardware H.264 Media Foundation encoder"]);
            }

            mod motion_quality {
                slot_case!(result, paired_motion_packets_keep_their_individual_playout_times, #[cfg(windows)], #[ignore = "Native 1080p60 motion, isolated decoder process, paired packet arrivals and a 60 Hz consumer"]);

                slot_case!(result, compare_identical_pan_before_and_after_h264, #[cfg(windows)], #[ignore = "1080p60 hardware H.264 quality comparison; synthetic camera pan, no capture or network"]);
            }
        }
    }
}

slot_case!(result, hardware_hevc_roundtrip, #[cfg(windows)], #[ignore = "Requires HEVC hardware encoder and decoder"]);

slot_case!(result, automatic_capture_switches_hevc_h264_without_restarting_source, #[cfg(windows)], #[ignore = "Fixture-owned WGC 4K capture with changing viewer codec capabilities"]);

mod stability {
    slot_case!(
        unit,
        encoding_stall_expires_despite_empty_replies_but_idle_sources_do_not
    );
    slot_case!(
        result,
        changed_video_parameters_are_rejected_before_decode_on_key_and_delta_frames
    );
    slot_case!(result, cropped_sps_cannot_hide_oversized_coded_surfaces);
    slot_case!(
        result,
        h264_backend_failure_selects_working_software_without_misclassifying_data
    );
    slot_case!(
        result,
        decoder_errors_keep_packet_identity_across_both_codec_switches
    );
}
