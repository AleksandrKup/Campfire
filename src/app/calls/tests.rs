use super::super::{Campfire, load_settings};
use crate::{storage::DataPaths, ui::window_preferences::WindowPreferences};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::sync::{Arc, Mutex};
#[cfg(windows)]
use winit::platform::windows::EventLoopBuilderExtWindows;
#[cfg(target_os = "linux")]
use winit::platform::x11::EventLoopBuilderExtX11;

struct MutedVoiceFixture {
    app: Campfire,
}

impl eframe::App for MutedVoiceFixture {
    fn ui(&mut self, interface: &mut egui::Ui, _: &mut eframe::Frame) {
        self.app.exiting = true;
        interface
            .ctx()
            .send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn on_exit(&mut self, graphics: Option<&eframe::glow::Context>) {
        eframe::App::on_exit(&mut self.app, graphics);
    }
}

#[cfg(windows)]
fn check_muted_join(app: &mut Campfire, unavailable_input: &str) -> Result<()> {
    app.settings.input_device = unavailable_input.into();
    app.call.muted = true;
    app.connect(None, Some("Synthetic muted voice check".into()));
    app.join_voice_channel()
        .context("muted join must only require an output device")?;
    ensure!(app.call.in_voice && app.call.muted);
    ensure!(app.call.audio.as_ref().unwrap().input_device_id().is_none());
    for _ in 0..10 {
        app.apply_audio_device_preferences();
        ensure!(app.settings.input_device == unavailable_input);
        ensure!(app.call.audio.as_ref().unwrap().input_device_id().is_none());
    }

    app.toggle_microphone();
    ensure!(
        app.call.muted,
        "failed input opening must leave the microphone muted"
    );
    ensure!(
        app.call.in_voice,
        "failed unmute must retain the listening channel"
    );
    ensure!(app.call.audio.as_ref().unwrap().input_device_id().is_none());
    ensure!(app.settings.input_device == unavailable_input);
    let failure = app.status.clone();
    ensure!(
        failure.contains("микрофон"),
        "input failure must be visible"
    );
    for _ in 0..10 {
        app.apply_audio_device_preferences();
        ensure!(
            app.status == failure,
            "muted polling must not retry input opening"
        );
        ensure!(app.settings.input_device == unavailable_input);
    }
    // Recover safely if an unmuted caller reaches preferences without an input.
    app.call.muted = false;
    app.apply_audio_device_preferences();
    ensure!(app.call.muted && app.call.in_voice);
    ensure!(app.settings.input_device == unavailable_input);
    let failure = app.status.clone();
    for _ in 0..10 {
        app.apply_audio_device_preferences();
        ensure!(app.status == failure);
        ensure!(app.settings.input_device == unavailable_input);
    }
    app.end_call();
    ensure!(!app.call.in_voice && app.call.audio.is_none());
    if let Some(handle) = app.room.handle.take() {
        handle.stop_and_wait()?;
    }
    println!(
        "Muted join and failed unmute retained output-only voice without opening a microphone or replacing the saved input"
    );
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "Requires Windows audio output and isolated native UI; invalid input, no microphone capture"]
fn muted_voice_join_and_failed_unmute_keep_listening_without_an_input_device() -> Result<()> {
    run_voice_fixture(|app, _| {
        [
            "wasapi:{0.0.1.00000000}.{00000000-0000-0000-0000-000000000000}",
            "invalid-device-id",
        ]
        .into_iter()
        .try_for_each(|input| check_muted_join(app, input))
    })
}

#[test]
#[ignore = "Requires native audio output and isolated UI; synthetic silent Opus, no microphone capture"]
fn voice_reaches_native_output_while_the_interface_is_not_polled() -> Result<()> {
    run_voice_fixture(|app, context| {
        use crate::media::voice_codec::{FRAME_SAMPLES, VoiceEncoder, VoiceHeader};
        use crate::networking::room::{self, Event};
        use crate::voice_channels::VoiceChannel;
        use std::time::{Duration, Instant};

        let recording = crate::voice_timing_fixture::start(&app.paths, Instant::now())?;
        let directory = app
            .paths
            .settings
            .join("Diagnostics")
            .join(format!("background-voice-{}", room::random_id()));
        std::fs::create_dir_all(&directory)?;
        let source = room::start_automatically_approved_fixture(
            directory,
            "Synthetic voice source".into(),
            None,
            true,
        );
        let result = (|| -> Result<()> {
            let started = Instant::now();
            let (invite, source_id) = loop {
                ensure!(
                    started.elapsed() < Duration::from_secs(20),
                    "Source did not start"
                );
                if let Ok(Event::Ready { invite, own_id }) =
                    source.events.recv_timeout(Duration::from_millis(20))
                {
                    break (invite, own_id);
                }
            };
            source.audio.select_channel(Some(VoiceChannel::General));
            app.call.muted = true;
            app.settings.voice_volumes.insert(source_id.clone(), 175);
            app.connect(Some(invite), None);
            while app.room.members.len() != 2 {
                ensure!(
                    started.elapsed() < Duration::from_secs(25),
                    "Two peers did not converge"
                );
                app.poll_events(context);
                std::thread::sleep(Duration::from_millis(10));
            }
            app.join_voice_channel()?;
            let route_deadline = Instant::now() + Duration::from_secs(5);
            let mut source_sees_listener = false;
            loop {
                app.poll_events(context);
                while let Ok(event) = source.events.try_recv() {
                    if let Event::Members(members) = event {
                        source_sees_listener = members.iter().any(|member| {
                            member.address.id.to_string() == app.room.own_id
                                && member.presence.is_in_voice_channel(VoiceChannel::General)
                        });
                    }
                }
                if source_sees_listener
                    && app.room.members.iter().any(|member| {
                        member.address.id.to_string() == source_id
                            && member.presence.is_in_voice_channel(VoiceChannel::General)
                    })
                {
                    break;
                }
                ensure!(
                    Instant::now() < route_deadline,
                    "Voice routes did not converge"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            ensure!(app.call.audio.as_ref().unwrap().input_device_id().is_none());
            let mut encoder = VoiceEncoder::new()?;
            let mut send_session = |session| -> Result<()> {
                for sequence in 0..25 {
                    source.audio.blocking_send(
                        encoder.encode(VoiceHeader { session, sequence }, &[0; FRAME_SAMPLES])?,
                    )?;
                    std::thread::sleep(Duration::from_millis(20));
                }
                std::thread::sleep(Duration::from_millis(100));
                Ok(())
            };
            let reached_output = |audio: &crate::media::audio::Audio, session, volume| {
                let deadline = Instant::now() + Duration::from_secs(1);
                while !audio.has_voice_playback(&source_id, session, volume) {
                    if Instant::now() >= deadline {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                true
            };
            send_session(44114)?;
            let audio = app.call.audio.as_ref().unwrap();
            ensure!(
                reached_output(audio, 44114, 175),
                "Voice remained outside the native output while the interface was not polled"
            );
            app.settings.voice_volumes.insert(source_id.clone(), 200);
            app.actions
                .push(crate::app::Action::VoiceVolume(source_id.clone()));
            app.apply_actions(context);
            let audio = app.call.audio.as_ref().unwrap();
            send_session(44115)?;
            ensure!(
                reached_output(audio, 44115, 200),
                "Live volume change was lost"
            );
            audio
                .deafened
                .store(true, std::sync::atomic::Ordering::Relaxed);
            send_session(44116)?;
            ensure!(
                !audio.has_voice_playback(&source_id, 44116, 200),
                "Deafened audio was queued"
            );
            audio.clear_voice_playback();
            audio.voice_volume(&source_id, 0);
            audio
                .deafened
                .store(false, std::sync::atomic::Ordering::Relaxed);
            send_session(44117)?;
            ensure!(
                !audio.has_voice_playback(&source_id, 44117, 0),
                "Muted peer was decoded"
            );
            audio.voice_volume(&source_id, 35);
            send_session(44118)?;
            ensure!(
                reached_output(audio, 44118, 35),
                "Voice did not recover after deafen and peer mute"
            );
            println!(
                "Native output received Opus without interface polling; saved175%, live200%/35%, deafen and peer mute passed"
            );
            Ok(())
        })();
        app.end_call();
        if let Some(handle) = app.room.handle.take() {
            handle.stop_and_wait()?;
        }
        source.stop_and_wait()?;
        if let Some(recording) = recording {
            recording.finish()?;
        }
        result
    })
}

#[test]
#[ignore = "Requires native audio output; synthetic silent stream packets, no capture"]
fn screen_audio_reaches_native_output_while_the_interface_is_not_polled() -> Result<()> {
    run_voice_fixture(|app, context| {
        use crate::networking::room::{self, Event};
        use std::time::{Duration, Instant};

        let directory = app
            .paths
            .settings
            .join(format!("background-screen-{}", room::random_id()));
        std::fs::create_dir_all(&directory)?;
        let source = room::start_automatically_approved_fixture(
            directory,
            "Synthetic screen audio source".into(),
            None,
            true,
        );
        let result = (|| -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(20);
            let (invite, source_id) = loop {
                ensure!(Instant::now() < deadline, "Source did not start");
                if let Ok(Event::Ready { invite, own_id }) =
                    source.events.recv_timeout(Duration::from_millis(20))
                {
                    break (invite, own_id);
                }
            };
            app.connect(Some(invite), None);
            while app.room.members.len() != 2 {
                ensure!(Instant::now() < deadline, "Two peers did not converge");
                app.poll_events(context);
                std::thread::sleep(Duration::from_millis(10));
            }
            app.watch_stream(source_id.clone())?;
            let watched_by = Instant::now() + Duration::from_secs(3);
            while source.video_send_pressure.feedback().viewers != 1 {
                ensure!(
                    Instant::now() < watched_by,
                    "Source did not accept the watch"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            // Only the network receiver and the native audio callback run here.
            for start in (0..96_u64).step_by(4) {
                for sequence in [start, start + 2, start + 1, start + 3] {
                    if sequence == 65 {
                        continue;
                    }
                    let mut packet = vec![0; 980];
                    packet[..4].copy_from_slice(b"CFA2");
                    packet[4..12].copy_from_slice(&1_u64.to_be_bytes());
                    packet[12..20].copy_from_slice(&sequence.to_be_bytes());
                    source.system_audio.blocking_send(packet.into())?;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let audio = app.call.audio.as_ref().unwrap();
            let played_by = Instant::now() + Duration::from_secs(2);
            let played = loop {
                if let Some(played) = audio.screen_audio_playhead(&source_id)
                    && played >= 72
                {
                    break played;
                }
                ensure!(
                    Instant::now() < played_by,
                    "Screen audio played through {:?}",
                    audio.screen_audio_playhead(&source_id)
                );
                std::thread::sleep(Duration::from_millis(5));
            };
            app.remove_view(&source_id);
            let audio = app.call.audio.as_ref().unwrap();
            let removed_by = Instant::now() + Duration::from_secs(1);
            while audio.screen_audio_playhead(&source_id).is_some() {
                ensure!(Instant::now() < removed_by, "Output kept a removed stream");
                std::thread::sleep(Duration::from_millis(5));
            }
            println!(
                "Screen audio played through frame {played} over QUIC without interface polling"
            );
            Ok(())
        })();
        app.end_call();
        if let Some(handle) = app.room.handle.take() {
            handle.stop_and_wait()?;
        }
        source.stop_and_wait()?;
        result
    })
}

fn run_voice_fixture(check: fn(&mut Campfire, &egui::Context) -> Result<()>) -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let paths = DataPaths::initialize()?;
    let mut settings = load_settings(&paths.settings)?;
    settings.value.network_mode = crate::networking::mode::NetworkMode::LocalNetwork;
    settings.value.close_to_tray = false;
    settings.value.output_device.clear();
    let preferences = WindowPreferences::load(&paths.settings)?;
    let result = Arc::new(Mutex::new(None));
    let report = result.clone();
    eframe::run_native(
        "Campfire — проверка входа без микрофона",
        eframe::NativeOptions {
            persist_window: false,
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([420.0, 180.0])
                .with_active(false),
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, settings, preferences);
            *report.lock().unwrap() = Some(check(&mut app, &creation.egui_ctx));
            Ok(Box::new(MutedVoiceFixture { app }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("Muted voice fixture: {error}"))?;
    result
        .lock()
        .unwrap()
        .take()
        .context("Muted voice fixture did not finish")?
}
