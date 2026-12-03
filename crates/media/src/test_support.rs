//! Capture and codec cases hosted by the permanent desktop test executable.

pub use crate::media::codec_process::channel::tests::bounded_messages_preserve_binary_frames_and_check_lengths_before_reading;
#[cfg(windows)]
pub use crate::media::codec_process::{Control, PresentationDevices, RemoteDecoder};
pub use crate::media::codec_workers::tests::panicking_job_releases_its_codec_and_does_not_poison_the_next_view;
pub use crate::media::codec_workers::tests::parked_codec_expires_even_while_the_next_view_waits_for_packets;
pub use crate::media::codec_workers::tests::reuses_one_idle_worker_and_drops_its_codec_on_the_same_thread;
pub use crate::media::codec_workers::tests::simultaneous_views_keep_only_one_idle_worker_and_release_each_codec;
pub use crate::media::screen::bitrate::fixture::impaired_voice_video;
pub use crate::media::screen::bitrate::tests::a_brief_loss_recovers_only_the_bitrate_recently_sent_to_one_viewer;
pub use crate::media::screen::bitrate::tests::a_clean_static_scene_ends_the_loss_episode_before_motion_returns;
pub use crate::media::screen::bitrate::tests::a_clear_path_ramps_up_to_the_configured_maximum;
pub use crate::media::screen::bitrate::tests::a_known_slow_path_sets_the_initial_video_budget;
pub use crate::media::screen::bitrate::tests::an_idle_delivery_estimate_expires_without_stranding_the_encoder_target;
pub use crate::media::screen::bitrate::tests::automatic_encoder_keeps_adapting_when_software_requires_a_new_session;
pub use crate::media::screen::bitrate::tests::automatic_rate_leaves_space_on_the_slowest_measured_path;
pub use crate::media::screen::bitrate::tests::automatic_rate_uses_demand_and_shares_the_budget_above_100_mbps;
pub use crate::media::screen::bitrate::tests::busy_single_viewer_stream_preserves_motion_budget_until_writes_block;
pub use crate::media::screen::bitrate::tests::configured_floor_allows_recovery_and_preserves_the_manual_ceiling;
pub use crate::media::screen::bitrate::tests::configured_floor_is_shared_at_start_under_pressure_and_after_viewer_changes;
pub use crate::media::screen::bitrate::tests::delay_and_loss_reduce_video_before_recovery_on_a_clear_path;
pub use crate::media::screen::bitrate::tests::delay_only_does_not_cap_video_far_below_observed_throughput;
pub use crate::media::screen::bitrate::tests::high_latency_starts_cautiously_then_the_fast_path_recovers;
pub use crate::media::screen::bitrate::tests::leaving_viewers_restore_the_floor_on_a_fixed_rate_software_session;
pub use crate::media::screen::bitrate::tests::loss_and_one_blocked_write_do_not_confirm_a_capacity_collapse;
pub use crate::media::screen::bitrate::tests::loss_recovery_leaves_room_on_a_slower_path_and_stops_when_viewers_change;
#[cfg(windows)]
pub use crate::media::screen::bitrate::tests::manual_headroom_is_applied_to_a_running_hardware_4k_encoder;
pub use crate::media::screen::bitrate::tests::manual_limit_headroom_can_fit_a_path_below_the_reduction_floor;
pub use crate::media::screen::bitrate::tests::manual_limit_reduces_from_the_actual_load_when_a_static_scene_is_congested;
pub use crate::media::screen::bitrate::tests::manual_limit_reserves_measured_headroom_after_pressure_then_resumes_probing;
pub use crate::media::screen::bitrate::tests::persistent_loss_without_queue_pressure_does_not_collapse_static_scene_quality;
pub use crate::media::screen::bitrate::tests::queue_pressure_can_still_reduce_a_stream_after_a_loss_only_backoff;
pub use crate::media::screen::bitrate::tests::resetting_samples_applies_new_high_latency_without_restarting_a_known_path;
pub use crate::media::screen::bitrate::tests::stable_audiences_recover_per_viewer_inside_the_shared_upload_budget;
pub use crate::media::screen::bitrate::tests::viewer_changes_apply_immediately_even_below_one_megabit_per_viewer;
pub use crate::media::screen::bitrate::tests::write_pressure_must_be_consecutive_and_sample_gaps_break_the_streak;
pub use crate::media::screen::preview::tests::a_local_frame_is_resized_and_keeps_its_visible_color;
pub use crate::media::screen::quality::tests::original_4k_and_explicit_resolution_limits_use_the_expected_dimensions;
#[cfg(windows)]
pub use crate::media::screen::source_end_fixture::closing_a_shared_window_reports_the_source_end;
#[cfg(windows)]
pub use crate::media::screen::source_end_fixture::repeated_local_previews_release_their_worker_after_success_and_cancellation;
pub use crate::media::screen::tests::a_ready_source_waits_for_activation_and_can_still_be_cancelled;
#[cfg(target_os = "linux")]
pub use crate::media::screen::tests::linux_x11_capture_reaches_the_isolated_decoder;
pub use crate::media::stream_statistics::tests::stage_rates_separate_packet_arrival_decoding_and_distinct_draws;
#[cfg(windows)]
pub use crate::media::video::codec::VideoEncoder;
#[cfg(windows)]
pub use crate::media::video::codec::tests::activation_probe::bare_media_foundation_encoder_activation_handle_counts;
#[cfg(windows)]
pub use crate::media::video::codec::tests::activation_probe::release_com_and_media_foundation_between_encoder_activations;
#[cfg(windows)]
pub use crate::media::video::codec::tests::activation_probe::release_media_foundation_between_encoder_activations;
#[cfg(windows)]
pub use crate::media::video::codec::tests::activation_probe::release_worker_thread_between_encoder_activations;
#[cfg(windows)]
pub use crate::media::video::codec::tests::decoder_reuse_requires_identical_complete_h264_parameter_sets;
#[cfg(windows)]
pub use crate::media::video::codec::tests::expired_media_foundation_codecs_do_not_accumulate_process_handles;
#[cfg(windows)]
pub use crate::media::video::codec::tests::isolated_process::isolated_codecs_exchange_4k_textures;
#[cfg(windows)]
pub use crate::media::video::codec::tests::isolated_process::stream::continuous_shared_textures_survive_worker_exit;
#[cfg(windows)]
pub use crate::media::video::codec::tests::isolated_process::stream::repeated_stream_worker_idle_expiry_bounds_parent_handles;
#[cfg(windows)]
pub use crate::media::video::codec::tests::maximum_sequence_does_not_overflow_decoder;
#[cfg(windows)]
pub use crate::media::video::codec::tests::media_foundation_workers_reuse_compatible_4k_streams;
#[cfg(windows)]
pub use crate::media::video::codec::tests::motion_quality::compare_identical_pan_before_and_after_h264;
#[cfg(windows)]
pub use crate::media::video::codec::tests::motion_quality::paired_motion_packets_keep_their_individual_playout_times;
#[cfg(windows)]
pub use crate::media::video::codec::tests::sharing_reuses_a_texture_encoder_only_on_the_original_d3d11_device;
pub use crate::media::video::encoder_options::tests::explicit_software_encoder_and_decoder_preserve_frames_without_gpu;
#[cfg(target_os = "linux")]
pub use crate::media::video::encoder_options::tests::linux_codec_worker_decodes_packets_without_stdout_interference;
pub use crate::media::video::encoder_options::tests::local_graphics_adapters_are_reported_without_device_identifiers;
pub use crate::media::video::encoder_options::tests::old_profiles_keep_hardware_and_explicit_software_survives_reload;
pub use crate::media::video::encoder_options::tests::software_4k60_packets_decode_at_native_resolution;
pub use crate::media::video::player::playout::tests::a_forward_timestamp_jump_cannot_starve_the_display_queue;
pub use crate::media::video::player::playout::tests::a_paint_just_before_the_deadline_does_not_cause_two_frames_to_collide;
pub use crate::media::video::player::playout::tests::bounded_bursts_keep_order_and_a_stalled_ui_catches_up;
pub use crate::media::video::player::playout::tests::discontinuities_and_repeated_timestamps_cannot_hold_a_frame_indefinitely;
pub use crate::media::video::player::tests::decoder_recovery_requests_a_keyframe_before_the_queue_overflows;
pub use crate::media::video::player::tests::lost_dependencies_require_a_valid_keyframe_even_if_queue_has_space_again;
pub use crate::media::video::player::tests::overflow_keeps_the_latest_valid_keyframe_and_following_frames;
pub use crate::media::video::tests::hardware_4k60_p2p_delivery;
pub use crate::media::video::tests::hardware_4k60_p2p_recovers_after_receive_burst;
pub use crate::media::video::tests::hardware_4k60_roundtrip_benchmark;
pub use crate::media::video::tests::p2p::pacer_skips_missed_intervals_after_an_encoder_stall;
pub use crate::media::video::tests::p2p::two_viewers_decode_without_polling_either_window;
#[cfg(target_os = "linux")]
pub use crate::media::video::tests::received_keyframe_preview_decodes_in_the_codec_worker;
pub use crate::media::video::tests::video_packets_preserve_native_resolution_and_reject_bad_headers;

pub fn decoded_frame(
    surface: moq_video::Surface,
) -> std::sync::Arc<crate::video::DecodedVideoFrame> {
    crate::video::DecodedVideoFrame::picture(
        crate::video::Picture::Local(surface),
        Default::default(),
        1,
        0,
    )
}

#[cfg(windows)]
pub use crate::media::video::encoder_options::tests::hardware_hevc_roundtrip;

#[cfg(windows)]
pub use crate::media::screen::source_end_fixture::automatic_capture_switches_hevc_h264_without_restarting_source;

pub use crate::media::screen::progress::tests::encoding_stall_expires_despite_empty_replies_but_idle_sources_do_not;
pub use crate::media::video::codec::stability_tests::{
    changed_video_parameters_are_rejected_before_decode_on_key_and_delta_frames,
    cropped_sps_cannot_hide_oversized_coded_surfaces,
    h264_backend_failure_selects_working_software_without_misclassifying_data,
};
pub use crate::media::video::player::tests::decoder_errors_keep_packet_identity_across_both_codec_switches;
