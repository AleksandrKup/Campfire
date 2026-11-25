use campfire_networking::video_wire::test_support;

#[tokio::test]
async fn a_valid_new_gop_overtakes_a_stalled_old_stream() -> anyhow::Result<()> {
    test_support::a_valid_new_gop_overtakes_a_stalled_old_stream().await
}

#[tokio::test]
async fn video_writer_reports_pressure_when_its_queue_has_lagged() -> anyhow::Result<()> {
    test_support::video_writer_reports_pressure_when_its_queue_has_lagged().await
}

#[tokio::test]
async fn an_unwatched_stream_does_not_read_a_video_payload() {
    test_support::an_unwatched_stream_does_not_read_a_video_payload().await
}

#[test]
fn keyframe_requests_are_coalesced_and_reach_the_capture_worker() {
    test_support::keyframe_requests_are_coalesced_and_reach_the_capture_worker();
}

#[test]
fn only_recent_path_estimates_limit_the_shared_stream() {
    test_support::only_recent_path_estimates_limit_the_shared_stream();
}

#[test]
fn sustained_rtt_growth_reports_pressure_but_isolated_spikes_do_not() {
    test_support::sustained_rtt_growth_reports_pressure_but_isolated_spikes_do_not();
}

#[test]
fn loss_pressure_uses_recent_bytes_and_ignores_sparse_traffic() {
    test_support::loss_pressure_uses_recent_bytes_and_ignores_sparse_traffic();
}

#[test]
fn an_inactive_high_latency_viewer_clears_after_the_observation_window() {
    test_support::an_inactive_high_latency_viewer_clears_after_the_observation_window();
}
