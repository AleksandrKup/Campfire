#[path = "../audio/mod.rs"]
mod audio;
mod codec_process;
mod image_preview;

include!("fixture_cases.rs");

#[cfg(test)]
pub(crate) use crate::storage::install_fixture_host;

mod desktop_audio {
    #[cfg(target_os = "linux")]
    mod capture {
        #[test]
        fn pcm_backlog_keeps_only_recent_complete_frames() {
            campfire_audio::desktop_capture::test_support::pcm_backlog_keeps_only_recent_complete_frames();
        }

        #[test]
        fn slow_catalog_refresh_does_not_pause_pcm_and_stops_cleanly() -> anyhow::Result<()> {
            campfire_audio::desktop_capture::test_support::slow_catalog_refresh_does_not_pause_pcm_and_stops_cleanly()
        }
    }

    #[cfg(windows)]
    mod tests {
        #[test]
        fn closed_application_window_fails_before_starting_any_loopback_capture() {
            campfire_audio::desktop_capture::test_support::closed_application_window_fails_before_starting_any_loopback_capture();
        }

        #[test]
        #[ignore = "Requires Windows process loopback audio support"]
        fn system_audio_capture_starts_and_stops_without_microphone() {
            campfire_audio::desktop_capture::test_support::system_audio_capture_starts_and_stops_without_microphone();
        }
    }

    mod source {
        mod tests {
            #[cfg(windows)]
            #[test]
            fn prepared_window_rejects_changed_owner_identity_and_closed_window()
            -> anyhow::Result<()> {
                campfire_audio::desktop_capture::test_support::prepared_window_rejects_changed_owner_identity_and_closed_window()
            }

            #[cfg(windows)]
            #[test]
            fn source_selection_never_falls_back_from_an_unselected_application_to_all_audio() {
                campfire_audio::desktop_capture::test_support::source_selection_never_falls_back_from_an_unselected_application_to_all_audio();
            }

            #[cfg(target_os = "linux")]
            #[test]
            fn audio_picker_deduplicates_processes_and_rejects_closed_sources() -> anyhow::Result<()>
            {
                campfire_audio::desktop_capture::test_support::audio_picker_deduplicates_processes_and_rejects_closed_sources()
            }
        }
    }
}

mod live_video {
    mod tests {
        #[test]
        fn live_tile_receives_source_pixels_and_unwatch_releases_the_slot() {
            campfire_platform::room_media::test_support::live_tile_receives_source_pixels_and_unwatch_releases_the_slot();
        }
    }

    #[cfg(windows)]
    mod composition {
        mod tests {
            #[test]
            #[ignore = "Requires Windows, DWM and a hardware H.264 device. Synthetic frame, no capture."]
            fn native_call_tile_presents_a_4k_decoder_texture() -> anyhow::Result<()> {
                crate::validate_ui_fixture_directory()?;
                crate::media::install_fixture_host();
                campfire_platform::room_media::test_support::native_call_tile_presents_a_4k_decoder_texture()
            }
        }
    }
}
