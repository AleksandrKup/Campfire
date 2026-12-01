//! Explicit local WASAPI lifecycle probe; muted capture, empty playback mixer.
use crate::process_resources::{ProcessSample, current_process_thread_count};
use anyhow::{Result, ensure};
use campfire_application::voice::AudioOutput;
use campfire_audio::{Audio, test_support::is_input_muted};
use std::time::{Duration, Instant};

#[test]
#[ignore = "Explicit repeated WASAPI input/output opens; muted microphone, no files or network"]
fn repeated_muted_audio_sessions_release_native_resources() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    ensure!(
        std::env::var("CAMPFIRE_TEST_MICROPHONE").as_deref() == Ok("1"),
        "Set CAMPFIRE_TEST_MICROPHONE=1 to enable the local muted input probe"
    );
    let started = Instant::now();
    let mut baseline = None;
    let mut baseline_threads = 0;
    let mut maximum_handles = 0;
    let mut maximum_private_bytes = 0;
    let mut maximum_threads = 0;
    for round in 0..16 {
        {
            let mut audio = Audio::open("")?;
            let (packets, mut received) = tokio::sync::mpsc::channel(8);
            let capture = packets.clone();
            audio.microphone(move |packet| capture.try_send(packet).is_ok(), "", true)?;
            std::thread::sleep(Duration::from_millis(150));
            ensure!(is_input_muted(&audio));
            ensure!(received.try_recv().is_err(), "Muted input emitted a packet");
            ensure!(
                audio.take_error().is_none(),
                "Audio device reported an error"
            );
            audio.microphone(move |packet| packets.try_send(packet).is_ok(), "", false)?;
            ensure!(audio.input_device_id().is_none());
        }
        std::thread::sleep(Duration::from_millis(500));
        let threads = current_process_thread_count()?;
        let sample = ProcessSample::read(round, started)?;
        println!(
            "CAMPFIRE_AUDIO_SOAK_SAMPLE {}",
            serde_json::json!({"process": sample, "threads": threads,
                "scope": "local_muted_input_empty_output_no_network"})
        );
        if round == 3 {
            baseline = Some(sample.clone());
            baseline_threads = threads;
        }
        if round >= 3 {
            maximum_handles = maximum_handles.max(sample.handles);
            maximum_private_bytes = maximum_private_bytes.max(sample.private_bytes);
            maximum_threads = maximum_threads.max(threads);
        }
    }
    let baseline = baseline.unwrap();
    ensure!(
        maximum_handles <= baseline.handles + 32,
        "WASAPI handles grew from {} to {maximum_handles}",
        baseline.handles
    );
    ensure!(
        maximum_private_bytes <= baseline.private_bytes + 64 * 1024 * 1024,
        "WASAPI private memory grew from {} to {maximum_private_bytes}",
        baseline.private_bytes
    );
    ensure!(
        maximum_threads <= baseline_threads + 8,
        "WASAPI threads grew from {baseline_threads} to {maximum_threads}"
    );
    Ok(())
}
