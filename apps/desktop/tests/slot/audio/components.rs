mod voice_codec {
    mod tests {
        #[test]
        fn accepts_only_framed_opus_and_handles_loss_in_playout_order() {
            campfire_audio::voice_codec::test_support::accepts_only_framed_opus_and_handles_loss_in_playout_order();
        }
    }
}

mod voice_buffer {
    mod tests {
        use campfire_audio::test_support::voice_buffer as test_support;

        #[test]
        fn a_backlog_drains_toward_forty_ms_without_losing_a_packet() {
            test_support::a_backlog_drains_toward_forty_ms_without_losing_a_packet();
        }

        #[test]
        fn low_jitter_does_not_trim_a_short_batch_before_the_output_reads_it() {
            test_support::low_jitter_does_not_trim_a_short_batch_before_the_output_reads_it();
        }

        #[test]
        fn playout_statistics_separate_concealment_and_packets_arriving_too_late() {
            test_support::playout_statistics_separate_concealment_and_packets_arriving_too_late();
        }

        #[test]
        fn ready_preroll_plays_a_buffered_burst_without_another_wait() {
            test_support::ready_preroll_plays_a_buffered_burst_without_another_wait();
        }

        #[test]
        fn ready_preroll_keeps_the_reorder_wait_until_the_gap_is_filled() {
            test_support::ready_preroll_keeps_the_reorder_wait_until_the_gap_is_filled();
        }

        #[test]
        fn ready_preroll_is_rechecked_when_trimming_replaces_the_queued_frames() {
            test_support::ready_preroll_is_rechecked_when_trimming_replaces_the_queued_frames();
        }

        #[test]
        fn an_old_packet_cannot_replay_after_an_empty_queue() {
            test_support::an_old_packet_cannot_replay_after_an_empty_queue();
        }

        #[test]
        fn a_pause_in_transmission_does_not_inflate_the_next_buffering_period() {
            test_support::a_pause_in_transmission_does_not_inflate_the_next_buffering_period();
        }

        #[test]
        fn reorders_before_playout_and_discards_duplicates_and_late_packets() {
            test_support::reorders_before_playout_and_discards_duplicates_and_late_packets();
        }

        #[test]
        fn a_missing_packet_occupies_one_slot_and_a_gap_stays_bounded() {
            test_support::a_missing_packet_occupies_one_slot_and_a_gap_stays_bounded();
        }

        #[test]
        fn a_long_loss_burst_cannot_delay_the_newest_packet_for_seconds() {
            test_support::a_long_loss_burst_cannot_delay_the_newest_packet_for_seconds();
        }

        #[test]
        fn burst_backlog_is_bounded_and_jitter_increases_rebuffer_delay() {
            test_support::burst_backlog_is_bounded_and_jitter_increases_rebuffer_delay();
        }
    }

    mod replay {
        use campfire_audio::test_support::voice_buffer as test_support;

        #[test]
        fn same_arrivals_preserve_steady_playback_and_resume_a_contiguous_burst_sooner() {
            test_support::same_arrivals_preserve_steady_playback_and_resume_a_contiguous_burst_sooner();
        }

        #[test]
        fn same_arrivals_resume_after_the_missing_prefix_frame_arrives() {
            test_support::same_arrivals_resume_after_the_missing_prefix_frame_arrives();
        }

        #[test]
        #[ignore = "Uses one local test-profile voice arrival CSV; opens no devices"]
        fn compare_local_voice_preroll_replay() -> anyhow::Result<()> {
            crate::validate_ui_fixture_directory()?;
            let diagnostics = crate::storage::initialize()?.settings.join("Diagnostics");
            test_support::compare_local_voice_preroll_replay(&diagnostics)
        }
    }
}

mod microphone_check {
    mod tests {
        #[test]
        #[ignore = "Opt-in real microphone capture, local only; monitor output muted"]
        fn real_microphone_check_captures_and_releases_without_network() -> anyhow::Result<()> {
            campfire_audio::microphone_check::test_support::real_microphone_check_captures_and_releases_without_network()
        }
    }
}
