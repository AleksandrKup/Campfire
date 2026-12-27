use anyhow::Result;
use moq_net::Timestamp;
use moq_video::Frame;

pub(super) enum Step {
    Submit,
    Drain,
}

/// Some hardware backends hold the first image until a later input frees
/// a reference slot. A shared, minimized window may never send that input.
#[derive(Default)]
pub(super) struct FirstPicture {
    replayed: Option<Timestamp>,
    replay_failure: Option<anyhow::Error>,
}

impl FirstPicture {
    pub(super) fn decode(
        &mut self,
        opening: bool,
        mut run: impl FnMut(Step) -> Result<Vec<Frame>>,
    ) -> Result<Vec<Frame>> {
        if opening {
            *self = Self::default();
        } else if let Some(error) = self.replay_failure.take() {
            return Err(error);
        }
        let mut frames = run(Step::Submit)?;
        if opening && frames.is_empty() {
            let first = run(Step::Drain)?;
            // Draining resets the reference chain. Submit the same IDR once
            // more so the next predicted picture can still be decoded.
            let Some(frame) = first.first() else {
                return run(Step::Submit);
            };
            match run(Step::Submit) {
                Ok(replay) if replay.is_empty() => self.replayed = Some(frame.timestamp),
                Ok(_) => {}
                // The still picture is valid. Surface the backend failure if
                // decoding continues on the same reference chain.
                Err(error) => self.replay_failure = Some(error),
            }
            return Ok(first);
        }

        // Do not count or present the replay a second time. Keep every other
        // image returned in the same batch, including one from a new session.
        if let Some(frame) = frames.first()
            && self.replayed.take() == Some(frame.timestamp)
        {
            frames.remove(0);
        }
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moq_video::{I420, Size, Surface};

    fn frame(at: u64) -> Result<Frame> {
        let size = Size::new(16, 16);
        let image = I420::new(size, vec![128; I420::len(size)?])?;
        Ok(Frame::new(
            Surface::I420(image),
            Timestamp::from_micros(at)?,
        ))
    }

    #[test]
    fn a_failed_replay_does_not_discard_a_complete_still_picture() -> Result<()> {
        for restart in [false, true] {
            let mut state = FirstPicture::default();
            let mut initial = true;
            let first = state.decode(true, |op| match op {
                Step::Submit if std::mem::take(&mut initial) => Ok(vec![]),
                Step::Drain => Ok(vec![frame(0)?]),
                Step::Submit => anyhow::bail!("replay failed"),
            })?;
            assert_eq!(first.len(), 1);
            let next = state.decode(restart, |_| Ok(vec![frame(1)?]));
            assert_eq!(next.is_ok(), restart);
        }
        Ok(())
    }

    #[test]
    fn delayed_first_image_is_shown_once_and_predicted_pictures_continue() -> Result<()> {
        let mut state = FirstPicture::default();
        for restart in [false, true] {
            let mut steps = 0;
            let first = state.decode(true, |op| {
                steps += 1;
                match (steps, op) {
                    (1 | 3, Step::Submit) => Ok(vec![]),
                    (2, Step::Drain) => Ok(vec![frame(0)?]),
                    _ => panic!("unexpected decoder operation"),
                }
            })?;
            assert_eq!(steps, 3);
            assert_eq!(first.len(), 1);
            let held = state.decode(false, |_| Ok(vec![]))?;
            assert!(held.is_empty());
            let next = state.decode(restart, |step| {
                assert!(matches!(step, Step::Submit));
                Ok(vec![frame(0)?, frame(16_667)?])
            })?;
            assert_eq!(next.len(), if restart { 2 } else { 1 });
            assert_eq!(
                next.last().unwrap().timestamp,
                Timestamp::from_micros(16_667)?
            );
        }
        let replay_ready = state.decode(true, {
            let mut first = true;
            move |step| match step {
                Step::Submit if std::mem::take(&mut first) => Ok(vec![]),
                Step::Submit | Step::Drain => Ok(vec![frame(7)?]),
            }
        })?;
        assert_eq!(replay_ready.len(), 1);
        assert!(state.replayed.is_none());
        Ok(())
    }
}
