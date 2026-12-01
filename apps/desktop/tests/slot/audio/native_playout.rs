//! Two real loopback room actors feed the native device while the GUI is idle.
use anyhow::{Context, Result, ensure};
use campfire_application::voice::AudioOutput;
use campfire_audio::{
    Audio, test_support,
    voice_codec::{FRAME_SAMPLES, VoiceEncoder, VoiceHeader},
};
use campfire_domain::voice_channels::VoiceChannel;
use campfire_networking::{
    mode::EndpointMode,
    room::{self, Command, Event, Invite, RoomHandle},
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

fn ready(room: &RoomHandle) -> Result<(Invite, String)> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(Event::Ready { invite, own_id }) =
            room.events.recv_timeout(Duration::from_millis(50))
        {
            return Ok((invite, own_id));
        }
    }
    anyhow::bail!("Loopback room did not start")
}

fn with_native_output(
    check: impl FnOnce(&RoomHandle, &RoomHandle, &Audio, &str) -> Result<()>,
) -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    let audio = Audio::open("")?;
    let directory = crate::storage::initialize()?
        .settings
        .join("Diagnostics")
        .join(format!(
            "native-playout-{}",
            campfire_infrastructure::random_id()
        ));
    let start = |name: &str, invite| -> Result<RoomHandle> {
        let profile = directory.join(name);
        std::fs::create_dir_all(&profile)?;
        Ok(room::start_automatically_approved_fixture(
            profile,
            name.to_owned(),
            invite,
            EndpointMode::Loopback,
        ))
    };
    let source = start("publisher", None)?;
    let (invite, source_id) = ready(&source)?;
    let listener = start("listener", Some(invite))?;
    ready(&listener)?;
    for handle in [&source, &listener] {
        handle.audio.select_channel(Some(VoiceChannel::General));
    }
    for handle in [&source, &listener] {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            ensure!(
                Instant::now() < deadline,
                "Loopback voice routes did not converge"
            );
            if let Ok(Event::Members(members)) =
                handle.events.recv_timeout(Duration::from_millis(50))
                && members.len() == 2
                && members.iter().all(|member| {
                    member.presence.voice_route().channel() == Some(VoiceChannel::General)
                })
            {
                break;
            }
        }
    }
    let result = check(&source, &listener, &audio, &source_id);
    let listener_stopped = listener.stop_and_wait();
    let source_stopped = source.stop_and_wait();
    result.and(listener_stopped).and(source_stopped)
}

fn await_output(check: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !check() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

#[test]
#[ignore = "Requires native audio output; synthetic silent Opus with no microphone"]
fn voice_reaches_native_output_while_the_interface_is_not_polled() -> Result<()> {
    with_native_output(|source, listener, audio, peer| {
        let _subscription = listener
            .audio_events
            .subscribe(audio.voice_sink(&HashMap::from([(peer.to_owned(), 175)])));
        ensure!(audio.input_device_id().is_none());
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
        for (session, gain) in [(44114, 175), (44115, 200)] {
            if session == 44115 {
                audio.voice_volume(peer, gain);
            }
            send_session(session)?;
            ensure!(
                await_output(|| test_support::has_voice_playback(audio, peer, session, gain)),
                "Native output missed session {session} or volume {gain}"
            );
        }
        audio.set_deafened(true);
        send_session(44116)?;
        ensure!(!test_support::has_voice_playback(audio, peer, 44116, 200));
        audio.clear_voice_playback();
        audio.voice_volume(peer, 0);
        audio.set_deafened(false);
        send_session(44117)?;
        ensure!(!test_support::has_voice_playback(audio, peer, 44117, 0));
        audio.voice_volume(peer, 35);
        send_session(44118)?;
        ensure!(
            await_output(|| test_support::has_voice_playback(audio, peer, 44118, 35)),
            "Voice did not resume"
        );
        Ok(())
    })
}

#[test]
#[ignore = "Requires native audio output; synthetic stream packets with no capture"]
fn screen_audio_reaches_native_output_while_the_interface_is_not_polled() -> Result<()> {
    with_native_output(|source, listener, audio, peer| {
        listener
            .screen_delivery
            .watch_audio(peer, audio.watch_screen_audio(peer, 1.0));
        listener.commands.blocking_send(Command::Watch {
            peer: peer.to_owned(),
            enabled: true,
        })?;
        ensure!(
            await_output(|| source.video_send_pressure.feedback().viewers == 1),
            "Publisher did not accept the watcher"
        );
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
        ensure!(
            await_output(|| test_support::screen_audio_playhead(audio, peer)
                .is_some_and(|sequence| sequence >= 72)),
            "Native output did not recover after the gap"
        );
        listener.screen_delivery.unwatch(peer);
        audio.unwatch_screen_audio(peer);
        await_output(|| test_support::screen_audio_playhead(audio, peer).is_none())
            .then_some(())
            .context("Native output kept a removed stream")
    })
}
