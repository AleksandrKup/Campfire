use super::Presence;
use iroh::EndpointId;

impl Presence {
    pub(super) fn update_stream_viewers(
        &mut self,
        subscribers: impl Iterator<Item = EndpointId>,
    ) -> bool {
        let mut current = if self.sharing {
            subscribers.collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        current.sort_unstable();
        if self.stream_viewers == current {
            return false;
        }
        self.stream_viewers = current;
        true
    }

    pub(super) fn normalize_stream_viewers(&mut self, publisher: EndpointId) {
        self.viewer_stream_samples
            .truncate(super::MAX_VIEWER_STREAM_SAMPLES);
        self.viewer_stream_samples
            .retain(|sample| sample.publisher != publisher);
        self.voice_link_samples
            .truncate(super::MAX_VIEWER_STREAM_SAMPLES);
        self.voice_link_samples
            .retain(|sample| sample.speaker != publisher);
        if self.media_sample_id.is_none() {
            self.viewer_stream_samples.clear();
            self.voice_link_samples.clear();
        } else if self.viewer_stream_samples.is_empty() && self.voice_link_samples.is_empty() {
            self.media_sample_id = None;
        }
        if self.sharing {
            self.stream_viewers.retain(|viewer| *viewer != publisher);
            self.stream_viewers.sort_unstable();
            self.stream_viewers.dedup();
        } else {
            self.stream_viewers.clear();
        }
    }
}

#[cfg(feature = "test-support")]
pub(crate) mod tests;
