use anyhow::{Result, ensure};
use campfire_audio::voice_codec::{FRAME_SAMPLES, VoiceEncoder, VoiceHeader};
use campfire_networking::room::RoomHandle;
use std::{
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

pub(super) const READINESS_WINDOW: Duration = Duration::from_secs(30);
pub(super) const READINESS_SEQUENCE: u64 = u64::MAX;
const RETRY_INTERVAL: Duration = Duration::from_millis(250);

pub(super) fn wait_for_voice_echo(
    handle: &RoomHandle,
    peer: &str,
    session: u64,
) -> Result<Duration> {
    let silence = VoiceEncoder::new()?.encode(
        VoiceHeader {
            session,
            sequence: READINESS_SEQUENCE,
        },
        &[0; FRAME_SAMPLES],
    )?;
    let started = Instant::now();
    let deadline = started + READINESS_WINDOW;
    loop {
        ensure!(
            Instant::now() < deadline,
            "The other test peer did not echo a readiness packet"
        );
        handle.audio.blocking_send(silence.clone())?;
        let retry_at = (Instant::now() + RETRY_INTERVAL).min(deadline);
        loop {
            let remaining = retry_at.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match handle.audio_events.recv_timeout(remaining) {
                Ok((from, reply)) if from == peer && reply == silence => {
                    return Ok(started.elapsed());
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => anyhow::bail!("Voice probe network stopped"),
            }
        }
    }
}
