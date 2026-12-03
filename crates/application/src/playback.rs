use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// The codec of the packet that failed, independent of later queued packets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamCodec {
    H264,
    H265,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecoderError {
    pub codec: Option<StreamCodec>,
    pub session: Option<u64>,
    pub detail: String,
}

impl std::fmt::Display for DecoderError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for DecoderError {}

/// Polls one decoder's playout queue and errors without waiting for a new frame.
pub trait FrameSource {
    type Frame;
    type Error;

    fn take_due(&self, now: Instant) -> (Option<Self::Frame>, Option<Duration>);
    fn take_error(&self) -> Option<Self::Error>;
}

/// Creates decoders and manages their reusable worker resources.
pub trait DecoderFactory {
    type Decoder: FrameSource;

    fn start_decoder(&self, wake: impl Fn(Duration) + Send + 'static) -> Self::Decoder;
    fn release_idle(&self);
}

struct Stream<Source: FrameSource> {
    source: Source,
    frame: Option<Source::Frame>,
}

/// Owns watched streams and retains the newest due frame for each stream.
pub struct Playback<Source: FrameSource> {
    streams: HashMap<String, Stream<Source>>,
}

impl<Source: FrameSource> Default for Playback<Source> {
    fn default() -> Self {
        Self {
            streams: HashMap::new(),
        }
    }
}

#[must_use]
pub struct PollResult<Error> {
    pub next_frame: Option<Instant>,
    pub error: Option<Error>,
}

impl<Source: FrameSource> Playback<Source> {
    /// Reuse an active decoder or start one when this peer is first watched.
    pub fn watch(&mut self, peer: String, start: impl FnOnce() -> Source) -> &Source {
        &self
            .streams
            .entry(peer)
            .or_insert_with(|| Stream {
                source: start(),
                frame: None,
            })
            .source
    }

    /// Release both the decoder and its last displayed frame.
    pub fn unwatch(&mut self, peer: &str) -> bool {
        self.streams.remove(peer).is_some()
    }

    pub fn is_watching(&self, peer: &str) -> bool {
        self.streams.contains_key(peer)
    }

    pub fn is_empty(&self) -> bool {
        self.streams.is_empty()
    }

    pub fn len(&self) -> usize {
        self.streams.len()
    }

    pub fn peers(&self) -> impl Iterator<Item = &str> {
        self.streams.keys().map(String::as_str)
    }

    pub fn sources(&self) -> impl Iterator<Item = (&str, &Source)> {
        self.streams
            .iter()
            .map(|(peer, stream)| (peer.as_str(), &stream.source))
    }

    pub fn source(&self, peer: &str) -> Option<&Source> {
        self.streams.get(peer).map(|stream| &stream.source)
    }

    pub fn frame(&self, peer: &str) -> Option<&Source::Frame> {
        self.streams.get(peer)?.frame.as_ref()
    }

    pub fn poll(&mut self, now: Instant) -> PollResult<Source::Error> {
        let mut result = PollResult {
            next_frame: None,
            error: None,
        };
        for stream in self.streams.values_mut() {
            let (frame, next) = stream.source.take_due(now);
            if let Some(frame) = frame {
                stream.frame = Some(frame);
            }
            if let Some(deadline) = next.and_then(|delay| now.checked_add(delay)) {
                result.next_frame = Some(
                    result
                        .next_frame
                        .map_or(deadline, |current| current.min(deadline)),
                );
            }
            while let Some(error) = stream.source.take_error() {
                result.error = Some(error);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
    };

    #[test]
    fn playout_tracks_the_next_deadline_and_keeps_the_frame_until_unwatch() {
        let mut playback = Playback::default();
        playback.watch("first".into(), || TestSource {
            frame: Cell::new(Some(7)),
            next: Some(Duration::from_millis(30)),
            errors: RefCell::new(VecDeque::from(["old", "new"])),
        });
        playback.watch("first".into(), || panic!("decoder already open"));
        playback.watch("second".into(), || TestSource {
            next: Some(Duration::from_millis(12)),
            ..TestSource::default()
        });
        let now = Instant::now();
        let result = playback.poll(now);
        assert_eq!(result.next_frame, Some(now + Duration::from_millis(12)));
        assert_eq!(result.error, Some("new"));
        assert_eq!(playback.frame("first"), Some(&7));
        assert!(playback.poll(now).error.is_none());
        assert_eq!(playback.frame("first"), Some(&7));
        assert!(playback.unwatch("first"));
        assert!(playback.frame("first").is_none());
        assert!(!playback.unwatch("first"));
    }

    #[derive(Default)]
    struct TestSource {
        frame: Cell<Option<u8>>,
        next: Option<Duration>,
        errors: RefCell<VecDeque<&'static str>>,
    }

    impl FrameSource for TestSource {
        type Frame = u8;
        type Error = &'static str;

        fn take_due(&self, _: Instant) -> (Option<Self::Frame>, Option<Duration>) {
            (self.frame.take(), self.next)
        }

        fn take_error(&self) -> Option<Self::Error> {
            self.errors.borrow_mut().pop_front()
        }
    }
}
