use bytes::Bytes;
use campfire_domain::voice_channels::VoiceChannel;
use settings::InputProcessing;

pub mod gate;
pub mod settings;

const SPEAKING_LEVEL: f32 = 0.025;

pub const MAX_PEER_GAIN_PERCENT: u16 = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerActivity {
    pub speaking: bool,
    pub muted: bool,
    pub deafened: bool,
    pub gain_percent: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerGain {
    pub peer: String,
    pub percent: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerGainError {
    NotConnected,
    Save,
}

/// Nonblocking delivery from the device callback. A busy destination drops its frame.
pub trait AudioPacketSender: Send + 'static {
    fn try_send_packet(&self, packet: Bytes) -> bool;
}

impl<F: Fn(Bytes) -> bool + Send + 'static> AudioPacketSender for F {
    fn try_send_packet(&self, packet: Bytes) -> bool {
        self(packet)
    }
}

/// The audio device and processing port used by the call workflow.
pub trait AudioOutput: Sized {
    type OpenError;
    type StreamError;

    fn open(device: &str) -> Result<Self, Self::OpenError>;
    fn allow_transmission(&self, allowed: bool);
    fn set_deafened(&self, deafened: bool);
    fn configure_capture(&self, processing: InputProcessing);
    fn input_activity(&self) -> InputActivity;
    fn take_error(&self) -> Option<Self::StreamError>;
}

pub struct InputActivity {
    pub clipped: bool,
    pub transmitting_level: Option<f32>,
}

pub struct AudioFeedback<Error> {
    pub clipped: bool,
    pub speaking: bool,
    pub error: Option<Error>,
}

pub fn ensure_output<Output: AudioOutput>(
    output: &mut Option<Output>,
    device: &str,
    deafened: bool,
    processing: InputProcessing,
) -> Result<(), Output::OpenError> {
    let output = match output {
        Some(output) => output,
        slot @ None => slot.insert(Output::open(device)?),
    };
    output.set_deafened(deafened);
    output.configure_capture(processing);
    Ok(())
}

pub fn update_output<Output: AudioOutput>(
    output: &Output,
    transmit: bool,
    deafened: bool,
    processing: InputProcessing,
) -> AudioFeedback<Output::StreamError> {
    output.allow_transmission(transmit);
    output.set_deafened(deafened);
    output.configure_capture(processing);
    let activity = output.input_activity();
    let mut error = None;
    while let Some(next) = output.take_error() {
        error = Some(next);
    }
    AudioFeedback {
        clipped: activity.clipped,
        speaking: activity
            .transmitting_level
            .is_some_and(|level| level > SPEAKING_LEVEL),
        error,
    }
}

/// The capture and playback resources associated with one joined room.
pub trait VoiceSession {
    type Error;

    fn subscribe_playback(&mut self);
    fn select_channel(&mut self, channel: Option<VoiceChannel>);
    fn set_capture(&mut self, enabled: bool) -> Result<(), Self::Error>;
    fn unsubscribe_playback(&mut self);
}

/// Attach playback before selecting a route. The microphone binds to the
/// selected route, which is cleared if capture initialization fails.
pub fn join<Session: VoiceSession>(
    session: &mut Session,
    channel: VoiceChannel,
    capture_enabled: bool,
) -> Result<(), Session::Error> {
    session.subscribe_playback();
    session.select_channel(Some(channel));
    if let Err(error) = session.set_capture(capture_enabled) {
        session.select_channel(None);
        session.unsubscribe_playback();
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    enum Step {
        Subscribe,
        Route(Option<VoiceChannel>),
        Capture(bool),
        Unsubscribe,
    }

    #[derive(Default)]
    struct TestSession {
        steps: Vec<Step>,
        fail_capture: bool,
    }

    impl VoiceSession for TestSession {
        type Error = &'static str;

        fn subscribe_playback(&mut self) {
            self.steps.push(Step::Subscribe);
        }

        fn select_channel(&mut self, channel: Option<VoiceChannel>) {
            self.steps.push(Step::Route(channel));
        }

        fn set_capture(&mut self, enabled: bool) -> Result<(), Self::Error> {
            self.steps.push(Step::Capture(enabled));
            if self.fail_capture {
                Err("device failure")
            } else {
                Ok(())
            }
        }

        fn unsubscribe_playback(&mut self) {
            self.steps.push(Step::Unsubscribe);
        }
    }

    #[test]
    fn muted_join_subscribes_and_routes_playback_without_starting_capture() {
        let mut session = TestSession::default();
        assert_eq!(join(&mut session, VoiceChannel::Games, false), Ok(()));
        assert_eq!(
            session.steps,
            [
                Step::Subscribe,
                Step::Route(Some(VoiceChannel::Games)),
                Step::Capture(false)
            ]
        );
    }

    #[test]
    fn capture_failure_rolls_back_the_route_then_releases_playback() {
        let mut session = TestSession {
            fail_capture: true,
            ..Default::default()
        };
        assert_eq!(
            join(&mut session, VoiceChannel::Chill, true),
            Err("device failure")
        );
        assert_eq!(
            session.steps,
            [
                Step::Subscribe,
                Step::Route(Some(VoiceChannel::Chill)),
                Step::Capture(true),
                Step::Route(None),
                Step::Unsubscribe,
            ]
        );
    }
}
